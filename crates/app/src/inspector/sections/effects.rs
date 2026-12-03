//! Effects: the layer's shadows and blurs, each with show/hide, a type
//! select, a detail popover (offset, blur, spread, color and "show behind"
//! for shadows; radius for blurs) and remove.

use gpui::{Context, Entity, IntoElement, SharedString, Window, div, prelude::*};
use misketch_core::{Blur, BoundProperty, Color, Effect, Shadow, StyleSlot};
use misketch_editor::Properties;

use super::{
    Controls, cell, effect_kinds::EffectKinds, held_row, row, side_popover,
    style_slot::StyleSlotControl,
};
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

/// The kinds of effect, as the type select offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    DropShadow,
    InnerShadow,
    LayerBlur,
    BackgroundBlur,
    Noise,
    Texture,
    Glass,
}

fn kind_of(effect: &Effect) -> Kind {
    match effect {
        Effect::DropShadow(_) => Kind::DropShadow,
        Effect::InnerShadow(_) => Kind::InnerShadow,
        Effect::LayerBlur(_) => Kind::LayerBlur,
        Effect::BackgroundBlur(_) => Kind::BackgroundBlur,
        Effect::Noise(_) => Kind::Noise,
        Effect::Texture(_) => Kind::Texture,
        Effect::Glass(_) => Kind::Glass,
    }
}

/// `effect` as another kind, keeping what carries over (a shadow's blur
/// becomes a blur's radius and back).
fn converted(effect: &Effect, kind: Kind) -> Effect {
    let shadow = match effect {
        Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => shadow.clone(),
        Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => Shadow {
            blur: blur.radius,
            visible: blur.visible,
            ..default_shadow()
        },
        other => Shadow {
            visible: other.is_visible(),
            ..default_shadow()
        },
    };
    let blur = Blur {
        radius: shadow.blur,
        visible: shadow.visible,
        progressive: None,
    };
    match kind {
        Kind::DropShadow => Effect::DropShadow(shadow),
        Kind::InnerShadow => Effect::InnerShadow(shadow),
        Kind::LayerBlur => Effect::LayerBlur(blur),
        Kind::BackgroundBlur => Effect::BackgroundBlur(blur),
        Kind::Noise => Effect::Noise(misketch_core::Noise::default()),
        Kind::Texture => Effect::Texture(misketch_core::Texture::default()),
        Kind::Glass => Effect::Glass(misketch_core::Glass::default()),
    }
}

/// Figma's default drop shadow: black at 25%, 4px down, 4px blur.
fn default_shadow() -> Shadow {
    Shadow {
        color: Color::rgba(0, 0, 0, 64),
        x: 0.,
        y: 4.,
        blur: 4.,
        spread: 0.,
        visible: true,
        blend_mode: Default::default(),
        show_behind: false,
    }
}

fn effects_write(change: impl Fn(&mut Vec<Effect>) + 'static) -> Write {
    Write::layers(move |node| {
        let mut effects = node.effects.clone();
        change(&mut effects);
        Some(Properties {
            effects: Some(effects),
            ..Properties::default()
        })
    })
}

/// A property of the effect at `index`.
pub(super) fn effect<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&Effect) -> Option<T> + 'static,
    write: impl Fn(&mut Effect, &T) + 'static,
) -> Property<T> {
    Property::new(
        &["effects"],
        move |node| read(node.effects.get(index)?),
        move |node, value| {
            let mut effects = node.effects.clone();
            write(effects.get_mut(index)?, value);
            Some(Properties {
                effects: Some(effects),
                ..Properties::default()
            })
        },
    )
}

/// A number of the effect's shadow (`shadow`) or blur (`blur`) part.
fn amount(
    index: usize,
    shadow: fn(&mut Shadow) -> &mut f64,
    blur: Option<fn(&mut Blur) -> &mut f64>,
) -> Property<f64> {
    effect(
        index,
        move |effect| match effect.clone() {
            Effect::DropShadow(mut value) | Effect::InnerShadow(mut value) => {
                Some(*shadow(&mut value))
            }
            Effect::LayerBlur(mut value) | Effect::BackgroundBlur(mut value) => {
                blur.map(|blur| *blur(&mut value))
            }
            _ => None,
        },
        move |effect, amount| match effect {
            Effect::DropShadow(value) | Effect::InnerShadow(value) => *shadow(value) = *amount,
            Effect::LayerBlur(value) | Effect::BackgroundBlur(value) => {
                if let Some(blur) = blur {
                    *blur(value) = amount.max(0.);
                }
            }
            _ => {}
        },
    )
}

fn shadow_color(effect: &Effect) -> Option<Color> {
    match effect {
        Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => Some(shadow.color),
        _ => None,
    }
}

fn set_shadow_color(effect: &mut Effect, change: impl FnOnce(Color) -> Color) {
    if let Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) = effect {
        shadow.color = change(shadow.color);
    }
}

/// The detail popover of one effect.
pub struct EffectDetail {
    x: NumberControl,
    y: NumberControl,
    blur: NumberControl,
    spread: NumberControl,
    hex: TextControl,
    opacity: NumberControl,
    show_behind: Toggle,
    /// Settings of blurs, noise, texture and glass.
    kinds: EffectKinds,
    /// Whether the effect has a blur radius (shadows and blurs).
    has_radius: bool,
    is_shadow: bool,
    is_drop_shadow: bool,
}

impl EffectDetail {
    fn new(index: usize, edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let show_behind = Toggle::checkbox(
            "Show behind transparent areas",
            effect(
                index,
                |effect| match effect {
                    Effect::DropShadow(shadow) => Some(shadow.show_behind),
                    _ => None,
                },
                |effect, value| {
                    if let Effect::DropShadow(shadow) = effect {
                        shadow.show_behind = *value;
                    }
                },
            ),
            edits,
        );
        let kinds = EffectKinds::new(index, edits, window, cx);
        let mut controls = Controls::new(edits, window, cx);
        let x = controls.number(
            "X",
            amount(index, |shadow| &mut shadow.x, None)
                .bindable(BoundProperty::EffectX { effect: index }),
        );
        let y = controls.number(
            "Y",
            amount(index, |shadow| &mut shadow.y, None)
                .bindable(BoundProperty::EffectY { effect: index }),
        );
        let blur = controls.number_in(
            "B",
            "",
            (0., f64::MAX),
            amount(
                index,
                |shadow| &mut shadow.blur,
                Some(|blur| &mut blur.radius),
            )
            .bindable(BoundProperty::EffectBlur { effect: index }),
        );
        let spread = controls.number(
            "S",
            amount(index, |shadow| &mut shadow.spread, None)
                .bindable(BoundProperty::EffectSpread { effect: index }),
        );
        let hex = controls.text(
            "#",
            effect(
                index,
                |effect| shadow_color(effect).map(|color| SharedString::from(color::hex(color))),
                |effect, text| {
                    set_shadow_color(effect, |color| {
                        color::parse_hex(text, color)
                            .map_or(color, |parsed| parsed.with_alpha(color.a))
                    })
                },
            )
            .bindable(BoundProperty::EffectColor { effect: index }),
        );
        let opacity = controls.number_in(
            "",
            "%",
            (0., 100.),
            effect(
                index,
                |effect| shadow_color(effect).map(|color| (color.opacity() * 100.).round()),
                |effect, percent| {
                    set_shadow_color(effect, |color| {
                        color.with_alpha((percent / 100. * 255.).round().clamp(0., 255.) as u8)
                    })
                },
            ),
        );
        Self {
            x,
            y,
            blur,
            spread,
            hex,
            opacity,
            show_behind,
            kinds,
            has_radius: false,
            is_shadow: false,
            is_drop_shadow: false,
        }
    }

    fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shadow = self.x.show(inspection, window, cx);
        self.y.show(inspection, window, cx);
        self.has_radius = self.blur.show(inspection, window, cx);
        self.spread.show(inspection, window, cx);
        self.hex.show(inspection, window, cx);
        self.opacity.show(inspection, window, cx);
        self.is_drop_shadow = self.show_behind.show(inspection);
        self.kinds.show(inspection, window, cx);
        cx.notify();
    }
}

impl Render for EffectDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.is_shadow {
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(held_row(
                    row([cell(self.x.field()), cell(self.y.field())]),
                    self.x.is_held() || self.y.is_held(),
                ))
                .child(held_row(
                    row([cell(self.blur.field()), cell(self.spread.field())]),
                    self.blur.is_held() || self.spread.is_held(),
                ))
                .child(held_row(
                    div()
                        .flex()
                        .gap(metrics::SPACE_1)
                        .child(div().flex_1().min_w_0().child(self.hex.field()))
                        .child(
                            div()
                                .w(metrics::COLOR_ALPHA_FIELD)
                                .child(self.opacity.field()),
                        ),
                    self.hex.is_held() || self.opacity.is_held(),
                ))
                .when(self.is_drop_shadow, |this| {
                    this.child(self.show_behind.element("show-behind"))
                })
        } else {
            // Blurs show their radius first; the other kinds only their own
            // settings (the radius field applies to none of them).
            let blur = self.has_radius.then(|| self.blur.field());
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .children(blur)
                .child(self.kinds.render(cx))
        };
        div()
            .w(metrics::INSPECTOR_POPOVER_WIDTH)
            .p(metrics::SPACE_3)
            .child(content)
    }
}

struct EffectRow {
    visible: Toggle,
    kind: Choice<Kind>,
    detail: Entity<EffectDetail>,
}

enum Listed {
    Hidden,
    Mixed,
    Effects(Vec<Effect>),
}

/// Shadows and blurs.
pub struct EffectsSection {
    edits: Edits,
    listed: Listed,
    rows: Vec<EffectRow>,
    open: Option<usize>,
    style: StyleSlotControl<EffectsSection>,
}

impl Section for EffectsSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            listed: Listed::Hidden,
            rows: Vec::new(),
            open: None,
            style: StyleSlotControl::new(StyleSlot::Effects, edits, |section| &mut section.style),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.style.show(inspection);
        self.listed = match inspection
            .selection
            .common(|node| Some(node.effects.clone()))
        {
            None => Listed::Hidden,
            Some(Shared::Mixed) => Listed::Mixed,
            Some(Shared::Same(effects)) => Listed::Effects(effects),
        };
        let count = match &self.listed {
            Listed::Effects(effects) => effects.len(),
            _ => 0,
        };
        while self.rows.len() < count {
            let index = self.rows.len();
            let row = self.new_row(index, window, cx);
            self.rows.push(row);
        }
        self.rows.truncate(count);
        if self.open.is_some_and(|open| open >= count) {
            self.open = None;
        }
        for row in &mut self.rows {
            row.visible.show(inspection);
            row.kind.show(inspection, cx);
            row.detail
                .update(cx, |detail, cx| detail.show(inspection, window, cx));
        }
        cx.notify();
        !matches!(self.listed, Listed::Hidden)
    }
}

impl EffectsSection {
    fn new_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> EffectRow {
        let visible = Toggle::swapping(
            Icon::Visible,
            Icon::Hidden,
            "Show/hide effect",
            effect(
                index,
                |effect| Some(effect.is_visible()),
                |effect, visible| effect.set_visible(*visible),
            ),
            &self.edits,
        );
        let kind = Controls::new(&self.edits, window, cx).select(
            vec![
                Opt::new(Kind::DropShadow, "Drop shadow"),
                Opt::new(Kind::InnerShadow, "Inner shadow"),
                Opt::new(Kind::LayerBlur, "Layer blur"),
                Opt::new(Kind::BackgroundBlur, "Background blur"),
                Opt::new(Kind::Noise, "Noise"),
                Opt::new(Kind::Texture, "Texture"),
                Opt::new(Kind::Glass, "Glass"),
            ],
            effect(
                index,
                |effect| Some(kind_of(effect)),
                |effect, kind| *effect = converted(effect, *kind),
            ),
        );
        let edits = self.edits.clone();
        let detail = cx.new(|cx| EffectDetail::new(index, &edits, window, cx));
        EffectRow {
            visible,
            kind,
            detail,
        }
    }

    fn render_row(
        &self,
        index: usize,
        row: &EffectRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let open = self.open == Some(index);
        let edits = self.edits.clone();
        let popover = open.then(|| {
            side_popover(
                ("effect-popover", index),
                row.detail.clone(),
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
                IconButton::new(("effect-detail", index), Icon::Effects, "Effect settings")
                    .active(open)
                    .on_click(cx.listener(move |section, _, _, cx| {
                        section.open = if section.open == Some(index) {
                            None
                        } else {
                            Some(index)
                        };
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(colors.text)
                    .child(row.kind.element(("effect-kind", index))),
            )
            .child(row.visible.element(("effect-visible", index)))
            .child(
                IconButton::new(("remove-effect", index), Icon::Minus, "Remove").on_click(
                    move |_, _, cx| {
                        edits.commit(
                            effects_write(move |effects| {
                                if index < effects.len() {
                                    effects.remove(index);
                                }
                            }),
                            cx,
                        )
                    },
                ),
            )
            .children(popover)
    }
}

impl Render for EffectsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let edits = self.edits.clone();
        let replace = matches!(self.listed, Listed::Mixed);
        let add =
            IconButton::new("add-effect", Icon::Plus, "Add effect").on_click(move |_, _, cx| {
                let shadow = Effect::DropShadow(default_shadow());
                let write = if replace {
                    effects_write(move |effects| *effects = vec![shadow.clone()])
                } else {
                    effects_write(move |effects| effects.push(shadow.clone()))
                };
                edits.commit(write, cx);
            });
        // A layer using an effect style shows the style instead.
        let button = self.style.button(cx);
        let style = self.style.render(window, cx);
        let mut section = PanelSection::new("Effects").action(button);
        if self.style.applied().is_some() {
            return section.children(style);
        }
        section = section.action(add).children(style);
        match &self.listed {
            Listed::Hidden => section,
            Listed::Mixed => section.child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child("Mixed. Add one to replace them all."),
            ),
            Listed::Effects(_) => {
                let rows: Vec<_> = self
                    .rows
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(index, row)| self.render_row(index, row, window, cx).into_any_element())
                    .collect();
                section.child(div().flex().flex_col().gap(metrics::SPACE_1).children(rows))
            }
        }
    }
}
