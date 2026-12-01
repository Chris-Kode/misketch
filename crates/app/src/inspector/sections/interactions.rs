//! Interactions (Prototype mode): what the selected layers do in the
//! prototype. Each row reads "trigger → action" and opens a popover with
//! the trigger (with its delay or key), the action (with the frame, layer,
//! link, variable or variant it leads to, and an overlay's placement) and
//! the transition. Fields edit that interaction of every selected layer
//! through `interaction.set`; rows are added and removed with
//! `interaction.add` and `interaction.remove`.

use std::{cell::RefCell, rc::Rc};

use gpui::{Context, Entity, IntoElement, SharedString, Window, div, prelude::*};
use misketch_core::{
    Color, Document, Node, NodeId, NodeKind, VariableId, VariableKind, VariableValue,
    prototype::{
        self, Action, Direction, Easing, Interaction, OverlayPosition, Transition, TransitionKind,
        Trigger,
    },
};
use misketch_editor::{
    Targets,
    commands::{InteractionAdd, InteractionRemove, InteractionSet},
};

use super::{Controls, flow_start::page_of, labeled, side_popover};
use crate::{
    components::{IconButton, PanelSection},
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Shared, Write,
        bind::{Choice, NumberControl, Opt, Property, TextControl, Toggle},
        color,
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

// ----- Triggers -----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TriggerKind {
    Click,
    Hover,
    Press,
    Drag,
    MouseEnter,
    MouseLeave,
    AfterDelay,
    KeyPress,
}

const TRIGGERS: [(TriggerKind, &str); 8] = [
    (TriggerKind::Click, "On click"),
    (TriggerKind::Hover, "While hovering"),
    (TriggerKind::Press, "While pressing"),
    (TriggerKind::Drag, "On drag"),
    (TriggerKind::MouseEnter, "Mouse enter"),
    (TriggerKind::MouseLeave, "Mouse leave"),
    (TriggerKind::AfterDelay, "After delay"),
    (TriggerKind::KeyPress, "Key press"),
];

fn trigger_kind(trigger: &Trigger) -> TriggerKind {
    match trigger {
        Trigger::Click => TriggerKind::Click,
        Trigger::Hover => TriggerKind::Hover,
        Trigger::Press => TriggerKind::Press,
        Trigger::Drag => TriggerKind::Drag,
        Trigger::MouseEnter => TriggerKind::MouseEnter,
        Trigger::MouseLeave => TriggerKind::MouseLeave,
        Trigger::AfterDelay { .. } => TriggerKind::AfterDelay,
        Trigger::KeyPress { .. } => TriggerKind::KeyPress,
    }
}

/// A trigger of `kind`, keeping `current` when it already is one; Figma's
/// defaults otherwise (800 ms, the Enter key).
fn trigger_of(kind: TriggerKind, current: &Trigger) -> Trigger {
    if trigger_kind(current) == kind {
        return current.clone();
    }
    match kind {
        TriggerKind::Click => Trigger::Click,
        TriggerKind::Hover => Trigger::Hover,
        TriggerKind::Press => Trigger::Press,
        TriggerKind::Drag => Trigger::Drag,
        TriggerKind::MouseEnter => Trigger::MouseEnter,
        TriggerKind::MouseLeave => Trigger::MouseLeave,
        TriggerKind::AfterDelay => Trigger::AfterDelay { delay_ms: 800 },
        TriggerKind::KeyPress => Trigger::KeyPress {
            key: "enter".into(),
        },
    }
}

fn trigger_name(trigger: &Trigger) -> String {
    match trigger {
        Trigger::AfterDelay { delay_ms } => format!("After {delay_ms} ms"),
        Trigger::KeyPress { key } => format!("Key {key}"),
        trigger => {
            let kind = trigger_kind(trigger);
            TRIGGERS
                .iter()
                .find(|(candidate, _)| *candidate == kind)
                .map_or_else(String::new, |(_, name)| (*name).to_string())
        }
    }
}

// ----- Actions -----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKind {
    Navigate,
    OpenOverlay,
    SwapOverlay,
    CloseOverlay,
    Back,
    ScrollTo,
    OpenLink,
    SetVariable,
    ChangeTo,
}

const ACTIONS: [(ActionKind, &str); 9] = [
    (ActionKind::Navigate, "Navigate to"),
    (ActionKind::OpenOverlay, "Open overlay"),
    (ActionKind::SwapOverlay, "Swap overlay"),
    (ActionKind::CloseOverlay, "Close overlay"),
    (ActionKind::Back, "Back"),
    (ActionKind::ScrollTo, "Scroll to"),
    (ActionKind::OpenLink, "Open link"),
    (ActionKind::SetVariable, "Set variable"),
    (ActionKind::ChangeTo, "Change to"),
];

fn action_kind(action: &Action) -> ActionKind {
    match action {
        Action::Navigate { .. } => ActionKind::Navigate,
        Action::OpenOverlay { .. } => ActionKind::OpenOverlay,
        Action::SwapOverlay { .. } => ActionKind::SwapOverlay,
        Action::CloseOverlay => ActionKind::CloseOverlay,
        Action::Back => ActionKind::Back,
        Action::ScrollTo { .. } => ActionKind::ScrollTo,
        Action::OpenLink { .. } => ActionKind::OpenLink,
        Action::SetVariable { .. } => ActionKind::SetVariable,
        Action::ChangeTo { .. } => ActionKind::ChangeTo,
    }
}

/// An action of `kind`, keeping `current` when it already is one and
/// carrying over its frame and transition where they fit. `None` when the
/// file has nothing for it to lead to (no other frame, no variable).
fn action_of(kind: ActionKind, current: &Action, choices: &Choices) -> Option<Action> {
    if action_kind(current) == kind {
        return Some(current.clone());
    }
    let transition = current.transition().copied().unwrap_or_default();
    let frame = || {
        current
            .target()
            .filter(|target| choices.frames.iter().any(|(id, _)| id == target))
            .or_else(|| choices.frames.first().map(|(id, _)| *id))
    };
    Some(match kind {
        ActionKind::Navigate => Action::Navigate {
            destination: frame()?,
            transition,
        },
        ActionKind::OpenOverlay => Action::OpenOverlay {
            overlay: frame()?,
            position: OverlayPosition::Center,
            close_on_click_outside: true,
            background: None,
            transition,
        },
        ActionKind::SwapOverlay => Action::SwapOverlay {
            overlay: frame()?,
            transition,
        },
        ActionKind::CloseOverlay => Action::CloseOverlay,
        ActionKind::Back => Action::Back,
        ActionKind::ScrollTo => Action::ScrollTo {
            layer: choices.layers.first()?.0,
            transition,
        },
        ActionKind::OpenLink => Action::OpenLink { url: String::new() },
        ActionKind::SetVariable => {
            let (variable, _, kind) = choices.variables.first()?;
            Action::SetVariable {
                variable: *variable,
                value: VariableValue::default_of(*kind),
            }
        }
        ActionKind::ChangeTo => Action::ChangeTo {
            variant: choices.variants.first()?.0,
            transition,
        },
    })
}

fn action_name(action: &Action, document: &Document) -> String {
    let kind = action_kind(action);
    let verb = ACTIONS
        .iter()
        .find(|(candidate, _)| *candidate == kind)
        .map_or("", |(_, name)| *name);
    let target = match action {
        Action::OpenLink { url } if !url.is_empty() => Some(url.clone()),
        Action::SetVariable { variable, .. } => document
            .library()
            .variable(*variable)
            .map(|variable| variable.name.clone()),
        action => action
            .target()
            .and_then(|target| document.node(target))
            .map(|node| node.name.clone()),
    };
    match target {
        Some(target) => format!("{verb} {target}"),
        None => verb.to_string(),
    }
}

/// The frame an action shows (navigate and the overlays).
fn frame_of(action: &Action) -> Option<NodeId> {
    match action {
        Action::Navigate { destination, .. } => Some(*destination),
        Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => Some(*overlay),
        _ => None,
    }
}

fn with_frame(action: &Action, frame: NodeId) -> Action {
    let mut action = action.clone();
    match &mut action {
        Action::Navigate { destination, .. } => *destination = frame,
        Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
            *overlay = frame
        }
        _ => {}
    }
    action
}

fn with_transition(action: &Action, new: Transition) -> Action {
    let mut action = action.clone();
    match &mut action {
        Action::Navigate { transition, .. }
        | Action::OpenOverlay { transition, .. }
        | Action::SwapOverlay { transition, .. }
        | Action::ScrollTo { transition, .. }
        | Action::ChangeTo { transition, .. } => *transition = new,
        _ => {}
    }
    action
}

// ----- Overlay positions -----

/// Overlay positions offered by name; a manual position keeps its point.
const POSITIONS: [(OverlayPosition, &str); 7] = [
    (OverlayPosition::Center, "Center"),
    (OverlayPosition::TopCenter, "Top center"),
    (OverlayPosition::TopLeft, "Top left"),
    (OverlayPosition::TopRight, "Top right"),
    (OverlayPosition::BottomCenter, "Bottom center"),
    (OverlayPosition::BottomLeft, "Bottom left"),
    (OverlayPosition::BottomRight, "Bottom right"),
];

// ----- Transitions -----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Animation {
    Instant,
    Dissolve,
    SmartAnimate,
    MoveIn,
    MoveOut,
    Push,
    SlideIn,
    SlideOut,
}

const ANIMATIONS: [(Animation, &str); 8] = [
    (Animation::Instant, "Instant"),
    (Animation::Dissolve, "Dissolve"),
    (Animation::SmartAnimate, "Smart animate"),
    (Animation::MoveIn, "Move in"),
    (Animation::MoveOut, "Move out"),
    (Animation::Push, "Push"),
    (Animation::SlideIn, "Slide in"),
    (Animation::SlideOut, "Slide out"),
];

fn animation_of(kind: TransitionKind) -> (Animation, Option<Direction>) {
    match kind {
        TransitionKind::Instant => (Animation::Instant, None),
        TransitionKind::Dissolve => (Animation::Dissolve, None),
        TransitionKind::SmartAnimate => (Animation::SmartAnimate, None),
        TransitionKind::MoveIn { direction } => (Animation::MoveIn, Some(direction)),
        TransitionKind::MoveOut { direction } => (Animation::MoveOut, Some(direction)),
        TransitionKind::Push { direction } => (Animation::Push, Some(direction)),
        TransitionKind::SlideIn { direction } => (Animation::SlideIn, Some(direction)),
        TransitionKind::SlideOut { direction } => (Animation::SlideOut, Some(direction)),
    }
}

fn kind_of(animation: Animation, direction: Direction) -> TransitionKind {
    match animation {
        Animation::Instant => TransitionKind::Instant,
        Animation::Dissolve => TransitionKind::Dissolve,
        Animation::SmartAnimate => TransitionKind::SmartAnimate,
        Animation::MoveIn => TransitionKind::MoveIn { direction },
        Animation::MoveOut => TransitionKind::MoveOut { direction },
        Animation::Push => TransitionKind::Push { direction },
        Animation::SlideIn => TransitionKind::SlideIn { direction },
        Animation::SlideOut => TransitionKind::SlideOut { direction },
    }
}

/// `transition` with a new animation: an instant one stays instant, and
/// a change from instant takes Figma's animated defaults.
fn with_animation(transition: &Transition, animation: Animation) -> Transition {
    let direction = animation_of(transition.kind).1.unwrap_or(Direction::Left);
    let kind = kind_of(animation, direction);
    if animation == Animation::Instant {
        return Transition {
            kind,
            ..*transition
        };
    }
    if transition.is_instant() {
        return Transition::animated(kind);
    }
    Transition {
        kind,
        ..*transition
    }
}

const DIRECTIONS: [(Direction, Icon, &str); 4] = [
    (Direction::Left, Icon::ChevronLeft, "Left"),
    (Direction::Right, Icon::ChevronRight, "Right"),
    (Direction::Up, Icon::ChevronUp, "Up"),
    (Direction::Down, Icon::ChevronDown, "Down"),
];

const EASINGS: [(Easing, &str); 7] = [
    (Easing::Linear, "Linear"),
    (Easing::EaseIn, "Ease in"),
    (Easing::EaseOut, "Ease out"),
    (Easing::EaseInOut, "Ease in and out"),
    (Easing::EaseInBack, "Ease in back"),
    (Easing::EaseOutBack, "Ease out back"),
    (Easing::EaseInOutBack, "Ease in and out back"),
];

// ----- What actions can lead to -----

/// The things in the file an action can lead to, gathered on every show
/// and shared with the controls that offer them.
#[derive(Default)]
struct Choices {
    /// Top-level frames of the page, other than the layer's own screen.
    frames: Vec<(NodeId, String)>,
    /// Layers in the layer's screen (scroll to).
    layers: Vec<(NodeId, String)>,
    /// Variants of the component set the layer's instance belongs to.
    variants: Vec<(NodeId, String)>,
    /// Every variable, with its type.
    variables: Vec<(VariableId, String, VariableKind)>,
}

impl Choices {
    fn of(document: &Document, layer: &Node) -> Self {
        let screen = prototype::screen_of(document, layer.id());
        let named = |id: NodeId| document.node(id).map(|node| (id, node.name.clone()));
        let frames = page_of(document, layer.id())
            .map(|page| {
                document
                    .children(page.id())
                    .iter()
                    .flat_map(|child| {
                        // Frames inside sections are screens too.
                        let section = document
                            .node(*child)
                            .is_some_and(|node| node.kind == NodeKind::Section);
                        if section {
                            document.children(*child).to_vec()
                        } else {
                            vec![*child]
                        }
                    })
                    .filter(|id| {
                        Some(*id) != screen && prototype::screen_of(document, *id) == Some(*id)
                    })
                    .filter_map(named)
                    .collect()
            })
            .unwrap_or_default();
        let layers = screen
            .map(|screen| document.descendants(screen).filter_map(named).collect())
            .unwrap_or_default();
        let instance = std::iter::once(layer.id())
            .chain(document.ancestors(layer.id()))
            .find(|id| {
                document
                    .node(*id)
                    .is_some_and(|node| node.kind == NodeKind::Instance)
            });
        let variants = instance
            .and_then(|instance| document.main_component(instance))
            .and_then(|main| document.parent(main))
            .filter(|set| {
                document
                    .node(*set)
                    .is_some_and(|node| node.kind == NodeKind::ComponentSet)
            })
            .map(|set| {
                document
                    .children(set)
                    .iter()
                    .copied()
                    .filter_map(named)
                    .collect()
            })
            .unwrap_or_default();
        let library = document.library();
        let variables = library
            .collections()
            .into_iter()
            .flat_map(|(collection, _)| library.variables(collection))
            .map(|(id, variable)| (id, variable.name.clone(), variable.kind))
            .collect();
        Self {
            frames,
            layers,
            variants,
            variables,
        }
    }

    fn options(list: &[(NodeId, String)]) -> Vec<Opt<NodeId>> {
        list.iter()
            .map(|(id, name)| Opt::new(*id, name.clone()))
            .collect()
    }
}

// ----- Binding -----

/// A part of the interaction at `index` of each selected layer. `write`
/// answers the whole interaction with the new value (`None` leaves the
/// layer alone); it runs as `interaction.set` on that layer.
fn interaction<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&Interaction) -> Option<T> + 'static,
    write: impl Fn(&Interaction, &T) -> Option<Interaction> + 'static,
) -> Property<T> {
    Property::new(
        &["interactions"],
        move |node| read(node.interactions.get(index)?),
        |_, _| None,
    )
    .routed(move |node, value| {
        let current = node.interactions.get(index)?;
        let changed = write(current, value)?;
        Some(Write::command(InteractionSet {
            layers: Targets::layers([node.id()]),
            index,
            trigger: Some(changed.trigger),
            action: Some(changed.action),
        }))
    })
}

/// A part of the interaction's transition.
fn transition<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&Transition) -> Option<T> + 'static,
    write: impl Fn(&Transition, &T) -> Transition + 'static,
) -> Property<T> {
    interaction(
        index,
        move |interaction| read(interaction.action.transition()?),
        move |interaction, value| {
            let current = interaction.action.transition()?;
            Some(Interaction {
                trigger: interaction.trigger.clone(),
                action: with_transition(&interaction.action, write(current, value)),
            })
        },
    )
}

/// A part of the interaction's action.
fn action<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&Action) -> Option<T> + 'static,
    write: impl Fn(&Action, &T) -> Option<Action> + 'static,
) -> Property<T> {
    interaction(
        index,
        move |interaction| read(&interaction.action),
        move |interaction, value| {
            Some(Interaction {
                trigger: interaction.trigger.clone(),
                action: write(&interaction.action, value)?,
            })
        },
    )
}

/// Hex with two alpha digits when the color is translucent (an overlay's
/// dimming usually is).
fn hex_with_alpha(color: Color) -> String {
    let hex = color::hex(color);
    if color.a == u8::MAX {
        hex
    } else {
        format!("{hex}{:02X}", color.a)
    }
}

fn parse_value(text: &str, kind: VariableKind, current: &VariableValue) -> Option<VariableValue> {
    let text = text.trim();
    Some(match kind {
        VariableKind::Color => {
            let base = match current {
                VariableValue::Color(color) => *color,
                _ => Color::WHITE,
            };
            VariableValue::Color(color::parse_hex(text, base)?)
        }
        VariableKind::Number => VariableValue::Number(text.parse().ok()?),
        VariableKind::String => VariableValue::String(text.to_string()),
        VariableKind::Boolean => VariableValue::Boolean(match text.to_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => true,
            "false" | "no" | "off" | "0" => false,
            _ => return None,
        }),
    })
}

// ----- The detail popover -----

/// The settings of one interaction.
pub struct InteractionDetail {
    choices: Rc<RefCell<Choices>>,
    trigger: Choice<TriggerKind>,
    delay: NumberControl,
    key: TextControl,
    action: Choice<ActionKind>,
    frame: Choice<NodeId>,
    position: Choice<OverlayPosition>,
    close_outside: Toggle,
    background: TextControl,
    scroll_target: Choice<NodeId>,
    url: TextControl,
    variable: Choice<VariableId>,
    value: TextControl,
    variant: Choice<NodeId>,
    animation: Choice<Animation>,
    direction: Choice<Direction>,
    easing: Choice<Easing>,
    duration: NumberControl,
    shown: Shown,
}

/// Which of the detail's controls apply.
#[derive(Default)]
struct Shown {
    delay: bool,
    key: bool,
    frame: bool,
    overlay: bool,
    scroll_target: bool,
    url: bool,
    variable: bool,
    variant: bool,
    transition: bool,
    direction: bool,
    animated: bool,
}

impl InteractionDetail {
    fn new(
        index: usize,
        edits: &Edits,
        choices: Rc<RefCell<Choices>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let close_outside = Toggle::checkbox(
            "Close when clicking outside",
            action(
                index,
                |action| match action {
                    Action::OpenOverlay {
                        close_on_click_outside,
                        ..
                    } => Some(*close_on_click_outside),
                    _ => None,
                },
                |action, close| {
                    let mut action = action.clone();
                    if let Action::OpenOverlay {
                        close_on_click_outside,
                        ..
                    } = &mut action
                    {
                        *close_on_click_outside = *close;
                    }
                    Some(action)
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let trigger = controls.select(
            TRIGGERS
                .iter()
                .map(|(kind, name)| Opt::new(*kind, *name))
                .collect(),
            interaction(
                index,
                |interaction| Some(trigger_kind(&interaction.trigger)),
                |interaction, kind| {
                    Some(Interaction {
                        trigger: trigger_of(*kind, &interaction.trigger),
                        action: interaction.action.clone(),
                    })
                },
            ),
        );
        let delay = controls.number_in(
            "",
            "ms",
            (0., f64::from(u32::MAX)),
            interaction(
                index,
                |interaction| match interaction.trigger {
                    Trigger::AfterDelay { delay_ms } => Some(f64::from(delay_ms)),
                    _ => None,
                },
                |interaction, delay| {
                    Some(Interaction {
                        trigger: Trigger::AfterDelay {
                            delay_ms: delay.round().max(0.) as u32,
                        },
                        action: interaction.action.clone(),
                    })
                },
            ),
        );
        let key = controls.text(
            "",
            interaction(
                index,
                |interaction| match &interaction.trigger {
                    Trigger::KeyPress { key } => Some(SharedString::from(key.clone())),
                    _ => None,
                },
                |interaction, key| {
                    let key = key.trim().to_lowercase();
                    (!key.is_empty()).then(|| Interaction {
                        trigger: Trigger::KeyPress { key },
                        action: interaction.action.clone(),
                    })
                },
            ),
        );
        let kind_choices = choices.clone();
        let action_choice = controls.select(
            ACTIONS
                .iter()
                .map(|(kind, name)| Opt::new(*kind, *name))
                .collect(),
            action(
                index,
                |action| Some(action_kind(action)),
                move |action, kind| action_of(*kind, action, &kind_choices.borrow()),
            ),
        );
        let frame = controls.select(
            Vec::new(),
            action(index, frame_of, |action, frame| {
                Some(with_frame(action, *frame))
            }),
        );
        let position = controls.select(
            POSITIONS
                .iter()
                .map(|(position, name)| Opt::new(*position, *name))
                .collect(),
            action(
                index,
                |action| match action {
                    Action::OpenOverlay { position, .. } => Some(*position),
                    _ => None,
                },
                |action, new| {
                    let mut action = action.clone();
                    if let Action::OpenOverlay { position, .. } = &mut action {
                        *position = *new;
                    }
                    Some(action)
                },
            ),
        );
        let background = controls.text(
            "#",
            action(
                index,
                |action| match action {
                    Action::OpenOverlay { background, .. } => Some(SharedString::from(
                        background.map(hex_with_alpha).unwrap_or_default(),
                    )),
                    _ => None,
                },
                |action, text| {
                    let mut action = action.clone();
                    if let Action::OpenOverlay { background, .. } = &mut action {
                        // An empty field removes the dimming.
                        *background = if text.trim().is_empty() {
                            None
                        } else {
                            Some(color::parse_hex(text, background.unwrap_or(Color::BLACK))?)
                        };
                    }
                    Some(action)
                },
            ),
        );
        let scroll_target = controls.select(
            Vec::new(),
            action(
                index,
                |action| match action {
                    Action::ScrollTo { layer, .. } => Some(*layer),
                    _ => None,
                },
                |action, target| {
                    let mut action = action.clone();
                    if let Action::ScrollTo { layer, .. } = &mut action {
                        *layer = *target;
                    }
                    Some(action)
                },
            ),
        );
        let url = controls.text(
            "",
            action(
                index,
                |action| match action {
                    Action::OpenLink { url } => Some(SharedString::from(url.clone())),
                    _ => None,
                },
                |_, url| {
                    Some(Action::OpenLink {
                        url: url.trim().to_string(),
                    })
                },
            ),
        );
        let variable_choices = choices.clone();
        let variable = controls.select(
            Vec::new(),
            action(
                index,
                |action| match action {
                    Action::SetVariable { variable, .. } => Some(*variable),
                    _ => None,
                },
                move |action, new| {
                    let choices = variable_choices.borrow();
                    let (_, _, kind) = choices.variables.iter().find(|(id, ..)| id == new)?;
                    let same_kind = match action {
                        Action::SetVariable { value, .. } => value.kind() == Some(*kind),
                        _ => false,
                    };
                    let value = match action {
                        Action::SetVariable { value, .. } if same_kind => value.clone(),
                        _ => VariableValue::default_of(*kind),
                    };
                    Some(Action::SetVariable {
                        variable: *new,
                        value,
                    })
                },
            ),
        );
        let value_choices = choices.clone();
        let value = controls.text(
            "",
            action(
                index,
                |action| match action {
                    // Shown as typed; aliases read as "→ name" elsewhere.
                    Action::SetVariable { value, .. } => Some(SharedString::from(match value {
                        VariableValue::Color(color) => color::hex(*color),
                        VariableValue::Number(number) => format!("{number}"),
                        VariableValue::String(text) => text.clone(),
                        VariableValue::Boolean(flag) => flag.to_string(),
                        VariableValue::Alias(_) => String::new(),
                    })),
                    _ => None,
                },
                move |action, text| {
                    let Action::SetVariable { variable, value } = action else {
                        return None;
                    };
                    let choices = value_choices.borrow();
                    let (_, _, kind) = choices.variables.iter().find(|(id, ..)| id == variable)?;
                    Some(Action::SetVariable {
                        variable: *variable,
                        value: parse_value(text, *kind, value)?,
                    })
                },
            ),
        );
        let variant = controls.select(
            Vec::new(),
            action(
                index,
                |action| match action {
                    Action::ChangeTo { variant, .. } => Some(*variant),
                    _ => None,
                },
                |action, new| {
                    let mut action = action.clone();
                    if let Action::ChangeTo { variant, .. } = &mut action {
                        *variant = *new;
                    }
                    Some(action)
                },
            ),
        );
        let animation = controls.select(
            ANIMATIONS
                .iter()
                .map(|(animation, name)| Opt::new(*animation, *name))
                .collect(),
            transition(
                index,
                |transition| Some(animation_of(transition.kind).0),
                |transition, animation| with_animation(transition, *animation),
            ),
        );
        let direction = Choice::segmented(
            DIRECTIONS
                .iter()
                .map(|(direction, icon, name)| Opt::icon(*direction, *icon, *name))
                .collect(),
            transition(
                index,
                |transition| animation_of(transition.kind).1,
                |transition, direction| Transition {
                    kind: kind_of(animation_of(transition.kind).0, *direction),
                    ..*transition
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let easing = controls.select(
            EASINGS
                .iter()
                .map(|(easing, name)| Opt::new(*easing, *name))
                .collect(),
            transition(
                index,
                |transition| (!transition.is_instant()).then_some(transition.easing),
                |transition, easing| Transition {
                    easing: *easing,
                    ..*transition
                },
            ),
        );
        let duration = controls.number_in(
            "",
            "ms",
            (0., f64::from(u32::MAX)),
            transition(
                index,
                |transition| {
                    (transition.kind != TransitionKind::Instant)
                        .then_some(f64::from(transition.duration_ms))
                },
                |transition, duration| Transition {
                    duration_ms: duration.round().max(0.) as u32,
                    ..*transition
                },
            ),
        );
        Self {
            choices,
            trigger,
            delay,
            key,
            action: action_choice,
            frame,
            position,
            close_outside,
            background,
            scroll_target,
            url,
            variable,
            value,
            variant,
            animation,
            direction,
            easing,
            duration,
            shown: Shown::default(),
        }
    }

    fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut Context<Self>) {
        {
            let choices = self.choices.borrow();
            self.frame
                .set_options(Choices::options(&choices.frames), cx);
            self.scroll_target
                .set_options(Choices::options(&choices.layers), cx);
            self.variant
                .set_options(Choices::options(&choices.variants), cx);
            self.variable.set_options(
                choices
                    .variables
                    .iter()
                    .map(|(id, name, _)| Opt::new(*id, name.clone()))
                    .collect(),
                cx,
            );
        }
        self.trigger.show(inspection, cx);
        self.action.show(inspection, cx);
        self.shown = Shown {
            delay: self.delay.show(inspection, window, cx),
            key: self.key.show(inspection, window, cx),
            frame: self.frame.show(inspection, cx),
            overlay: self.position.show(inspection, cx),
            scroll_target: self.scroll_target.show(inspection, cx),
            url: self.url.show(inspection, window, cx),
            variable: self.variable.show(inspection, cx),
            variant: self.variant.show(inspection, cx),
            transition: self.animation.show(inspection, cx),
            direction: self.direction.show(inspection, cx),
            animated: self.duration.show(inspection, window, cx),
        };
        self.close_outside.show(inspection);
        self.background.show(inspection, window, cx);
        self.value.show(inspection, window, cx);
        self.easing.show(inspection, cx);
        cx.notify();
    }
}

impl Render for InteractionDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = &self.shown;
        let frame_label = match self.action.value() {
            Some(ActionKind::Navigate) => "Destination",
            _ => "Overlay",
        };
        div()
            .w(metrics::INSPECTOR_POPOVER_WIDTH)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(labeled("Trigger", self.trigger.element("trigger"), cx))
            .when(shown.delay, |this| {
                this.child(labeled("Delay", self.delay.field(), cx))
            })
            .when(shown.key, |this| {
                this.child(labeled("Key", self.key.field(), cx))
            })
            .child(labeled("Action", self.action.element("action"), cx))
            .when(shown.frame, |this| {
                this.child(labeled(frame_label, self.frame.element("frame"), cx))
            })
            .when(shown.overlay, |this| {
                this.child(labeled("Position", self.position.element("position"), cx))
                    .child(labeled("Background", self.background.field(), cx))
                    .child(self.close_outside.element("close-outside"))
            })
            .when(shown.scroll_target, |this| {
                this.child(labeled(
                    "Layer",
                    self.scroll_target.element("scroll-target"),
                    cx,
                ))
            })
            .when(shown.url, |this| this.child(self.url.field()))
            .when(shown.variable, |this| {
                this.child(labeled("Variable", self.variable.element("variable"), cx))
                    .child(labeled("Value", self.value.field(), cx))
            })
            .when(shown.variant, |this| {
                this.child(labeled("Variant", self.variant.element("variant"), cx))
            })
            .when(shown.transition, |this| {
                this.child(labeled(
                    "Animation",
                    self.animation.element("animation"),
                    cx,
                ))
            })
            .when(shown.direction, |this| {
                this.child(self.direction.element("direction"))
            })
            .when(shown.animated, |this| {
                this.child(labeled("Easing", self.easing.element("easing"), cx))
                    .child(labeled("Duration", self.duration.field(), cx))
            })
    }
}

// ----- The section -----

/// How the selected layers' interactions are listed.
enum Listed {
    Hidden,
    /// The layers have different numbers of interactions.
    Mixed,
    /// One summary per interaction (Mixed where the layers differ).
    Rows(Vec<SharedString>),
}

/// The interactions of the selected layers.
pub struct InteractionsSection {
    edits: Edits,
    listed: Listed,
    details: Vec<Entity<InteractionDetail>>,
    open: Option<usize>,
    choices: Rc<RefCell<Choices>>,
    /// What a new interaction does: navigate to the first other frame, or
    /// go back when there is none.
    new_action: Action,
}

impl Section for InteractionsSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            listed: Listed::Hidden,
            details: Vec::new(),
            open: None,
            choices: Rc::default(),
            new_action: Action::Back,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        let Some(first) = selection.nodes().first() else {
            self.listed = Listed::Hidden;
            self.open = None;
            return false;
        };
        let document = selection.document();
        *self.choices.borrow_mut() = Choices::of(document, first);
        self.new_action = match self.choices.borrow().frames.first() {
            Some((destination, _)) => Action::Navigate {
                destination: *destination,
                transition: Transition::default(),
            },
            None => Action::Back,
        };
        self.listed = match selection.common(|node| Some(node.interactions.len())) {
            Some(Shared::Same(count)) => Listed::Rows(
                (0..count)
                    .map(|index| {
                        let summary = Shared::of(selection.nodes().iter().map(|node| {
                            let interaction = &node.interactions[index];
                            format!(
                                "{} → {}",
                                trigger_name(&interaction.trigger),
                                action_name(&interaction.action, document)
                            )
                        }));
                        match summary {
                            Some(Shared::Same(summary)) => summary.into(),
                            _ => "Mixed".into(),
                        }
                    })
                    .collect(),
            ),
            _ => Listed::Mixed,
        };
        let count = match &self.listed {
            Listed::Rows(rows) => rows.len(),
            _ => 0,
        };
        while self.details.len() < count {
            let (index, edits, choices) =
                (self.details.len(), self.edits.clone(), self.choices.clone());
            self.details
                .push(cx.new(|cx| InteractionDetail::new(index, &edits, choices, window, cx)));
        }
        self.details.truncate(count);
        if self.open.is_some_and(|open| open >= count) {
            self.open = None;
        }
        // A connection chosen on the canvas opens its interaction.
        if let Some((layer, index)) = self.edits.take_interaction_request()
            && selection.nodes().len() == 1
            && first.id() == layer
            && index < count
        {
            self.open = Some(index);
        }
        for detail in &self.details {
            detail.update(cx, |detail, cx| detail.show(inspection, window, cx));
        }
        cx.notify();
        true
    }
}

impl InteractionsSection {
    fn render_row(
        &self,
        index: usize,
        summary: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let open = self.open == Some(index);
        let edits = self.edits.clone();
        let popover = open.then(|| {
            side_popover(
                ("interaction-popover", index),
                self.details[index].clone(),
                cx.listener(|section, _, _, cx| {
                    section.open = None;
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        div()
            .relative()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .child(
                IconButton::new(("interaction-detail", index), Icon::Settings, "Interaction")
                    .active(open)
                    .on_click(cx.listener(move |section, _, _, cx| {
                        section.open = (section.open != Some(index)).then_some(index);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .child(summary.clone()),
            )
            .child(
                IconButton::new(("remove-interaction", index), Icon::Minus, "Remove").on_click(
                    move |_, _, cx| {
                        edits.commit(
                            Write::command(InteractionRemove {
                                layers: Targets::selection(),
                                index: Some(index),
                            }),
                            cx,
                        )
                    },
                ),
            )
            .children(popover)
    }
}

impl Render for InteractionsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let edits = self.edits.clone();
        let action = self.new_action.clone();
        let add = IconButton::new("add-interaction", Icon::Plus, "Add interaction").on_click(
            move |_, _, cx| {
                edits.commit(
                    Write::command(InteractionAdd {
                        layers: Targets::selection(),
                        trigger: None,
                        action: action.clone(),
                    }),
                    cx,
                )
            },
        );
        let section = PanelSection::new("Interactions").action(add);
        match &self.listed {
            Listed::Hidden => section,
            Listed::Mixed => section.child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child("Mixed"),
            ),
            Listed::Rows(summaries) if summaries.is_empty() => section,
            Listed::Rows(summaries) => {
                let rows: Vec<_> = summaries
                    .clone()
                    .iter()
                    .enumerate()
                    .map(|(index, summary)| {
                        self.render_row(index, summary, window, cx)
                            .into_any_element()
                    })
                    .collect();
                section.child(div().flex().flex_col().gap(metrics::SPACE_1).children(rows))
            }
        }
    }
}
