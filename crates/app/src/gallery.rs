//! `misketch --gallery`: one window showing every component in every state,
//! switchable between light and dark, so the design system can be reviewed in
//! two screenshots.

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, ScrollHandle,
    UniformListScrollHandle, Window, div, point, prelude::*, px, size,
};

use crate::{
    actor::{Actor, ActorCursor, Avatar, CursorGlide, NameTag, SelectionMode, SelectionOutline},
    app::{self, FocusNext, FocusPrevious},
    command_bar::CommandBar,
    components::{
        Button, ButtonKind, CheckState, Checkbox, Dialog, EmptyState, Field, IconButton, Menu,
        MenuSlot, PanelSection, Row, ScrollArea, Select, Splitter, Swatch, TextArea, TextInput,
        TreeExpansion, VirtualList, field::FieldLabel, tooltip::Tooltip,
    },
    icons::Icon,
    theme::{AppearancePreference, Theme, ThemeStyled, TypeStyle, metrics, radius},
    toolbar::Toolbar,
    window_state,
};

/// Opens the gallery window.
pub fn open(cx: &mut App) {
    let bounds = window_state::centered(
        gpui::size(
            metrics::WINDOW_DEFAULT_WIDTH,
            metrics::WINDOW_DEFAULT_HEIGHT,
        ),
        cx,
    );
    let options = app::window_options("misketch gallery", bounds);
    cx.open_window(options, |window, cx| {
        Theme::follow_system(window, cx);
        cx.new(|cx| Gallery::new(window, cx))
    })
    .expect("the gallery window should open");
}

struct Gallery {
    focus_handle: FocusHandle,
    fields: Vec<Entity<Field>>,
    rename: Entity<TextInput>,
    message: Entity<TextArea>,
    select: Entity<Select>,
    menu: Entity<Menu>,
    tooltip: gpui::AnyView,
    dialog: Entity<Dialog>,
    command_bar: Entity<CommandBar>,
    open_dialog: Option<Entity<Dialog>>,
    context_menu: MenuSlot,
    checks: [CheckState; 2],
    list: UniformListScrollHandle,
    tree: TreeExpansion<usize>,
    split: gpui::Pixels,
    split_origin: gpui::Pixels,
    scroll: ScrollHandle,
    glide: CursorGlide,
    stage_origin: gpui::Point<gpui::Pixels>,
    inspector: Entity<crate::inspector::gallery::InspectorGallery>,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = vec![
            cx.new(|cx| Field::number("X", 120., window, cx)),
            cx.new(|cx| Field::number("W", 240., window, cx)),
            cx.new(|cx| Field::number(FieldLabel::Icon(Icon::CornerRadius), 8., window, cx)),
            cx.new(|cx| Field::number("°", 45., window, cx).unit("°", cx)),
            cx.new(|cx| {
                let mut field = Field::number("H", 0., window, cx);
                field.set_mixed(cx);
                field
            }),
            cx.new(|cx| {
                let mut field = Field::number("Y", 64., window, cx);
                field.set_held_by(Some(Actor::agent("Claude")), window, cx);
                field
            }),
            cx.new(|cx| Field::text("#", "1F5EFF", window, cx).mono()),
            cx.new(|cx| {
                Field::number("%", 100., window, cx)
                    .unit("%", cx)
                    .range(0., 100.)
            }),
        ];
        let rename = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text("Header frame", cx);
            input
        });
        let message = cx.new(|cx| {
            let mut area = TextArea::new(window, cx);
            area.set_placeholder("Ask Claude");
            area.set_max_lines(4);
            area.set_text(
                "Make the header 64px tall.\nKeep the logo where it is, and use the existing Brand / Primary style for the button.",
                cx,
            );
            area
        });
        let select = cx.new(|cx| Select::new(["Fixed", "Hug", "Fill"], Some(1), cx));
        let menu = Self::sample_menu(window, cx);
        let tooltip = Tooltip::builder("Frame", Some("f".into()))(window, cx);
        let dialog = Self::sample_dialog(cx);
        let command_bar = cx.new(|cx| {
            let mut bar = CommandBar::new(crate::commands::blank_catalog(cx), window, cx);
            bar.set_query("ali", cx);
            bar
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut tree = TreeExpansion::default();
        tree.expand(0);
        Self {
            focus_handle,
            fields,
            rename,
            message,
            select,
            menu,
            tooltip,
            dialog,
            command_bar,
            open_dialog: None,
            context_menu: MenuSlot::default(),
            checks: [CheckState::Checked, CheckState::Unchecked],
            list: UniformListScrollHandle::new(),
            tree,
            split: metrics::ROW_HEIGHT * 3.,
            split_origin: px(0.),
            scroll: ScrollHandle::new(),
            glide: CursorGlide::at(point(px(130.), px(96.))),
            stage_origin: point(px(0.), px(0.)),
            inspector: cx.new(|cx| crate::inspector::gallery::InspectorGallery::new(window, cx)),
        }
    }

    fn sample_menu(window: &mut Window, cx: &mut App) -> Entity<Menu> {
        Menu::build(window, cx, |menu| {
            menu.item("Copy", |_, _| {})
                .shortcut("cmd-c")
                .item("Paste over selection", |_, _| {})
                .shortcut("cmd-shift-r")
                .disabled(true)
                .separator()
                .item("Show rulers", |_, _| {})
                .checked(true)
                .shortcut("shift-r")
                .submenu("Align", |menu| {
                    menu.item("Align left", |_, _| {})
                        .icon(Icon::AlignLeft)
                        .shortcut("alt-a")
                        .item("Align right", |_, _| {})
                        .icon(Icon::AlignRight)
                        .shortcut("alt-d")
                })
                .separator()
                .item("Rename layer", |_, _| {})
                .shortcut("cmd-r")
        })
    }

    fn sample_dialog(cx: &mut App) -> Entity<Dialog> {
        cx.new(|cx| {
            Dialog::new("Revert Claude's run", cx)
                .body("14 changes to Frame 3 will be undone. Your own changes stay.")
                .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
                .action("Revert run", ButtonKind::Primary, |_, _| {}, cx)
        })
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = Self::sample_dialog(cx);
        cx.subscribe(&dialog, |this, _, _: &gpui::DismissEvent, cx| {
            this.open_dialog = None;
            cx.notify();
        })
        .detach();
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.open_dialog = Some(dialog);
        cx.notify();
    }

    fn open_context_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = Self::sample_menu(window, cx);
        self.context_menu
            .open(menu, Some(position), window, cx, |this: &mut Gallery| {
                &mut this.context_menu
            });
    }
}

impl Focusable for Gallery {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// A titled column block in the gallery.
fn block(title: &'static str, cx: &App) -> gpui::Div {
    let colors = Theme::of(cx).colors();
    div().flex().flex_col().gap(metrics::SPACE_2).child(
        div()
            .type_style(TypeStyle::Label)
            .text_color(colors.text_2)
            .child(title),
    )
}

fn line() -> gpui::Div {
    div().flex().items_center().gap(metrics::SPACE_2)
}

fn color_chip(name: &'static str, color: gpui::Hsla, cx: &App) -> AnyElement {
    let colors = Theme::of(cx).colors();
    line()
        .child(Swatch::new(color))
        .child(
            div()
                .type_style(TypeStyle::Label)
                .text_color(colors.text_2)
                .child(name),
        )
        .into_any_element()
}

/// Sample layer tree for the tree rows.
struct SampleNode {
    key: usize,
    name: &'static str,
    icon: Icon,
    children: Vec<SampleNode>,
}

impl crate::components::TreeNode for SampleNode {
    type Key = usize;

    fn key(&self) -> usize {
        self.key
    }

    fn children(&self) -> &[SampleNode] {
        &self.children
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.glide.is_moving() {
            window.request_animation_frame();
        }
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let claude = Actor::agent("Claude");
        let ana = Actor::human("Ana", 0);
        let ben = Actor::human("Ben", 1);

        let appearance = line().children(AppearancePreference::ALL.iter().map(|preference| {
            let preference = *preference;
            Button::new(preference.label(), preference.label())
                .kind(if theme.preference() == preference {
                    ButtonKind::Default
                } else {
                    ButtonKind::Quiet
                })
                .on_click(move |_, _, cx| Theme::set_preference(preference, cx))
        }));

        let type_scale = block("type", cx).children(
            [
                (TypeStyle::Title, "Title 16/24 · Revert run"),
                (TypeStyle::Body, "Body 13/20 · Claude renamed 14 layers"),
                (TypeStyle::Ui, "UI 12/16 · Frame 3"),
                (TypeStyle::UiStrong, "UI strong 12/16 · Inspector"),
                (TypeStyle::Label, "Label mono 11/16 · 0123456789 px"),
                (TypeStyle::Tag, "Tag mono 11/14 · 1111 / 8888"),
            ]
            .map(|(style, text)| div().type_style(style).text_color(colors.text).child(text)),
        );

        let palette = block("chrome", cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(metrics::SPACE_3)
                    .gap_y(metrics::SPACE_1)
                    .children([
                        color_chip("canvas", colors.canvas, cx),
                        color_chip("surface", colors.surface, cx),
                        color_chip("raised", colors.surface_raised, cx),
                        color_chip("hover", colors.surface_hover, cx),
                        color_chip("active", colors.surface_active, cx),
                        color_chip("text", colors.text, cx),
                        color_chip("text-2", colors.text_2, cx),
                        color_chip("text-3", colors.text_3, cx),
                        color_chip("accent", colors.accent, cx),
                        color_chip("danger", colors.danger, cx),
                        color_chip("warning", colors.warning, cx),
                        color_chip("success", colors.success, cx),
                    ]),
            )
            .child(
                line().children(
                    [
                        claude.clone(),
                        ana.clone(),
                        ben.clone(),
                        Actor::human("Cy", 2),
                        Actor::human("Di", 3),
                        Actor::human("Ed", 4),
                        Actor::human("Flo", 5),
                    ]
                    .map(|actor| Swatch::new(actor.fill())),
                ),
            );

        let icons_1x = div()
            .flex()
            .flex_wrap()
            .gap(metrics::SPACE_2)
            .text_color(colors.text)
            .children(Icon::ALL.iter().map(|icon| {
                div()
                    .id(icon.name())
                    .child(icon.element())
                    .tooltip(Tooltip::builder(icon.name(), None))
            }));
        let icons = block("icons", cx).child(icons_1x);

        let buttons = block("buttons", cx)
            .child(
                line()
                    .flex_wrap()
                    .child(Button::new("b-primary", "Revert run").kind(ButtonKind::Primary))
                    .child(Button::new("b-default", "Share"))
                    .child(Button::new("b-quiet", "Open project").kind(ButtonKind::Quiet))
                    .child(Button::new("b-danger", "Delete page").kind(ButtonKind::Destructive)),
            )
            .child(
                line()
                    .child(
                        Button::new("b-primary-off", "Export")
                            .kind(ButtonKind::Primary)
                            .disabled(true),
                    )
                    .child(Button::new("b-default-off", "Detach").disabled(true))
                    .child(
                        Button::new("b-dialog", "Open dialog").in_dialog().on_click(
                            cx.listener(|this, _, window, cx| this.open_dialog(window, cx)),
                        ),
                    ),
            )
            .child(
                line()
                    .child(IconButton::new("ib-1", Icon::Plus, "Add page").shortcut("cmd-shift-n"))
                    .child(
                        IconButton::new("ib-2", Icon::Visible, "Hide layer")
                            .shortcut("cmd-shift-h"),
                    )
                    .child(IconButton::new("ib-3", Icon::Lock, "Lock layer").active(true))
                    .child(IconButton::new("ib-4", Icon::Export, "Export").disabled(true))
                    .child(
                        IconButton::new("ib-5", Icon::Frame, "Frame")
                            .in_toolbar()
                            .active(true)
                            .shortcut("f"),
                    )
                    .child(
                        IconButton::new("ib-6", Icon::Pen, "Pen")
                            .in_toolbar()
                            .shortcut("p"),
                    )
                    .child(div().child(self.tooltip.clone())),
            )
            .child(div().pt(metrics::SPACE_2).child(Toolbar::preview()));

        let fields = block("fields", cx)
            .child(div().flex().flex_col().gap(metrics::SPACE_2).children(
                self.fields.chunks(2).enumerate().map(|(row, pair)| {
                    // The third row holds the field Claude is changing.
                    div()
                        .when(row == 2, |this| this.mt(metrics::HELD_TAG_CLEARANCE))
                        .grid()
                        .grid_cols(2)
                        .gap(metrics::SPACE_2)
                        .children(pair.iter().cloned())
                }),
            ))
            .child(div().pt(metrics::SPACE_3).child(self.select.clone()))
            .child(
                line()
                    .child(
                        Checkbox::new("check-a", self.checks[0])
                            .label("Clip content")
                            .on_toggle(cx.listener(|this, state, _, cx| {
                                this.checks[0] = *state;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("check-b", self.checks[1])
                            .label("Show in exports")
                            .on_toggle(cx.listener(|this, state, _, cx| {
                                this.checks[1] = *state;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                line()
                    .child(Checkbox::new("check-c", CheckState::Mixed).label("Mixed"))
                    .child(
                        Checkbox::new("check-d", CheckState::Checked)
                            .label("Disabled")
                            .disabled(true),
                    ),
            );

        let roots = vec![SampleNode {
            key: 0,
            name: "Header",
            icon: Icon::Frame,
            children: vec![
                SampleNode {
                    key: 1,
                    name: "Logo",
                    icon: Icon::Vector,
                    children: vec![],
                },
                SampleNode {
                    key: 2,
                    name: "Navigation",
                    icon: Icon::AutoLayoutHorizontal,
                    children: vec![SampleNode {
                        key: 5,
                        name: "Link",
                        icon: Icon::Text,
                        children: vec![],
                    }],
                },
                SampleNode {
                    key: 3,
                    name: "Sign in",
                    icon: Icon::Instance,
                    children: vec![],
                },
            ],
        }];
        let flat = self.tree.flatten(&roots);
        let tree_rows = flat.iter().map(|row| {
            let key = row.node.key;
            let mut item = Row::new(("tree", key), row.node.name)
                .icon(row.node.icon)
                .depth(row.depth)
                .selected(key == 1)
                .presence((key == 3).then(|| claude.fill()))
                .on_disclosure(cx.listener(move |this, _, _, cx| {
                    this.tree.toggle(&key);
                    cx.notify();
                }))
                .hover_control(IconButton::new(("vis", key), Icon::Visible, "Hide"))
                .hover_control(IconButton::new(("lock", key), Icon::Unlock, "Lock"));
            item = if row.has_children {
                item.disclosure(row.expanded)
            } else {
                item.leaf()
            };
            item.into_any_element()
        });
        let rows = block("rows", cx).child(
            div()
                .w(metrics::RIGHT_PANEL_WIDTH)
                .docked(theme)
                .border_1()
                .border_color(colors.rule)
                .children(tree_rows)
                .child(
                    Row::new("r-muted", "Hidden layer")
                        .icon(Icon::Rectangle)
                        .muted(true)
                        .leaf(),
                )
                .child(
                    Row::new("r-rename", "")
                        .icon(Icon::Frame)
                        .leaf()
                        .renaming(Some(self.rename.clone())),
                )
                .child(
                    Row::new("r-hl", "Highlighted (keyboard)")
                        .icon(Icon::Ellipse)
                        .highlighted(true)
                        .leaf(),
                )
                .child(
                    Row::new("r-history", "Renamed 14 layers")
                        .leading(div().size(metrics::AGENT_MARKER).bg(colors.text))
                        .trailing("12:04"),
                ),
        );

        let menu = block("menu · context menu", cx).child(
            div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex()
                        .child(div().floating(theme).child(self.menu.clone())),
                )
                .child(
                    div()
                        .id("context-target")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(metrics::MENU_MIN_WIDTH)
                        .h(metrics::SPACE_7)
                        .rounded(radius::R2)
                        .border_1()
                        .border_dashed()
                        .border_color(colors.rule_strong)
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text_2)
                        .child("Right-click")
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                                this.open_context_menu(event.position, window, cx)
                            }),
                        ),
                ),
        );

        let list = block("virtual list · 10,000 rows", cx).child(
            div()
                .h(metrics::ROW_HEIGHT * 4.)
                .w(metrics::RIGHT_PANEL_WIDTH)
                .docked(theme)
                .border_1()
                .border_color(colors.rule)
                .child(VirtualList::new(
                    "ten-thousand",
                    10_000,
                    &self.list,
                    |range, _, _| {
                        range
                            .map(|index| {
                                Row::new(("row", index), format!("Rectangle {}", index + 1))
                                    .icon(Icon::Rectangle)
                                    .trailing(format!("{}", index % 97))
                            })
                            .collect()
                    },
                )),
        );

        let split = self.split;
        let panels = block("panel sections · splitter · scroll", cx).child(
            div()
                .flex()
                .flex_col()
                .relative()
                .h(metrics::ROW_HEIGHT * 8.)
                .w(metrics::RIGHT_PANEL_WIDTH)
                .docked(theme)
                .border_1()
                .border_color(colors.rule)
                .child({
                    let gallery = cx.entity();
                    gpui::canvas(
                        move |bounds, _, cx| {
                            gallery.update(cx, |gallery, _| gallery.split_origin = bounds.top())
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full()
                })
                .child(
                    div().h(split).flex_none().overflow_hidden().child(
                        PanelSection::new("Layout")
                            .first()
                            .action(
                                IconButton::new("ps-add", Icon::Plus, "Add auto layout")
                                    .shortcut("shift-a"),
                            )
                            .child(
                                line()
                                    .child(
                                        IconButton::new(
                                            "al-h",
                                            Icon::AutoLayoutHorizontal,
                                            "Horizontal",
                                        )
                                        .active(true),
                                    )
                                    .child(IconButton::new(
                                        "al-v",
                                        Icon::AutoLayoutVertical,
                                        "Vertical",
                                    ))
                                    .child(IconButton::new("al-w", Icon::AutoLayoutWrap, "Wrap")),
                            ),
                    ),
                )
                .child(Splitter::horizontal("gallery-split").on_drag(cx.listener(
                    |this, y: &gpui::Pixels, _, cx| {
                        this.split = (*y - this.split_origin)
                            .clamp(metrics::ROW_HEIGHT * 2., metrics::ROW_HEIGHT * 6.);
                        cx.notify();
                    },
                )))
                .child(
                    div().flex_1().min_h_0().child(
                        ScrollArea::new("gallery-scroll")
                            .track_scroll(&self.scroll)
                            .child(
                                PanelSection::new("Effects")
                                    .first()
                                    .action(IconButton::new("fx-add", Icon::Plus, "Add effect"))
                                    .children((0..8).map(|index| {
                                        line()
                                            .type_style(TypeStyle::Ui)
                                            .text_color(colors.text)
                                            .child(
                                                Icon::Effects.element().text_color(colors.text_2),
                                            )
                                            .child(format!("Drop shadow {}", index + 1))
                                    })),
                            ),
                    ),
                ),
        );

        let stage = |height: gpui::Pixels| {
            div()
                .relative()
                .h(height)
                .w_full()
                .bg(colors.canvas)
                .border_1()
                .border_color(colors.rule)
                .overflow_hidden()
        };
        let actors = block("actors", cx)
            .child(
                line()
                    .child(Avatar::new(&ana))
                    .child(Avatar::new(&ben))
                    .child(Avatar::new(&claude))
                    .child(NameTag::new(&ana).status(Some("typing".into())))
                    .child(NameTag::new(&claude).status(Some("reading 12 layers".into())))
                    .child(NameTag::new(&claude).status(Some("needs an answer".into()))),
            )
            .child(
                stage(metrics::SPACE_7 * 3.)
                    .child(
                        SelectionOutline::new(
                            &claude,
                            Bounds::new(point(px(24.), px(36.)), size(px(120.), px(72.))),
                            SelectionMode::Editing,
                        )
                        .status(Some("editing".into())),
                    )
                    .child(SelectionOutline::new(
                        &ana,
                        Bounds::new(point(px(184.), px(36.)), size(px(96.), px(72.))),
                        SelectionMode::Reading,
                    ))
                    .child(
                        ActorCursor::new(&claude, self.glide.position())
                            .status(Some("editing".into())),
                    )
                    .child(ActorCursor::new(&ben, point(px(300.), px(20.))).idle(true))
                    .child({
                        // Click the stage to send Claude's cursor there.
                        let gallery = cx.entity();
                        gpui::canvas(
                            move |bounds, _, cx| {
                                gallery
                                    .update(cx, |gallery, _| gallery.stage_origin = bounds.origin)
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    })
                    .id("stage")
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            let target = event.position - this.stage_origin;
                            this.glide.travel_to(target, cx);
                            cx.notify();
                        }),
                    ),
            );

        let empty = block("empty state · dialog · command bar", cx)
            .child(
                div()
                    .h(metrics::SPACE_7 * 2.)
                    .docked(theme)
                    .border_1()
                    .border_color(colors.rule)
                    .child(
                        EmptyState::new("No comments on this page")
                            .action(Button::new("es-add", "Add comment").kind(ButtonKind::Quiet)),
                    ),
            )
            .child(stage(metrics::SPACE_7 * 4.).child(self.dialog.clone()))
            .child(self.command_bar.clone());

        let text_area = block("text area · enter sends, shift-enter adds a line", cx).child(
            div()
                .px(metrics::SPACE_2)
                .py(metrics::SPACE_1)
                .rounded(radius::R2)
                .bg(colors.surface_raised)
                .border_1()
                .border_color(colors.rule)
                .type_style(TypeStyle::Body)
                .text_color(colors.text)
                .child(self.message.clone()),
        );

        let column = |width: gpui::Pixels| {
            div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_5)
                .w(width)
                .flex_none()
        };
        div()
            .id("gallery")
            .key_context(crate::keymap::ROOT_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(
                cx.listener(|_, action: &crate::keymap::RunCommand, window, cx| {
                    if !crate::commands::run_window_command(&action.id, window, cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .relative()
            .size_full()
            .bg(colors.surface)
            .text_color(colors.text)
            .type_style(TypeStyle::Ui)
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(metrics::TOP_BAR_HEIGHT)
                    .px(metrics::PANEL_PADDING)
                    .border_b(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .child(div().type_style(TypeStyle::UiStrong).child("Gallery"))
                    .child(appearance),
            )
            .child(
                div()
                    .flex()
                    .gap(metrics::SPACE_4)
                    .p(metrics::SPACE_4)
                    .child(
                        column(metrics::LEFT_PANEL_WIDTH + metrics::SPACE_6)
                            .child(type_scale)
                            .child(palette)
                            .child(icons)
                            .child(buttons),
                    )
                    .child(
                        column(metrics::RIGHT_PANEL_WIDTH)
                            .child(fields)
                            .child(menu)
                            .child(text_area),
                    )
                    .child(
                        column(metrics::RIGHT_PANEL_WIDTH)
                            .child(rows)
                            .child(list)
                            .child(panels),
                    )
                    .child(
                        column(metrics::COMMAND_BAR_WIDTH)
                            .child(actors)
                            .child(empty),
                    )
                    .child(column(metrics::INSPECTOR_POPOVER_WIDTH).child(self.inspector.clone())),
            )
            .children(
                self.context_menu
                    .render(cx, |this: &mut Gallery| &mut this.context_menu),
            )
            .children(self.open_dialog.clone())
    }
}
