//! The inspector's components in the design-system gallery
//! (`misketch --gallery`): each one live, with its state kept here instead
//! of in a document.

use gpui::{AnyElement, App, Context, Entity, IntoElement, Window, div, prelude::*};

use crate::{
    components::{
        Field, IconButton, Select,
        alignment_grid::{AlignmentGrid, GridChoice},
        checkerboard::checkerboard,
        color_picker::{ColorPicker, Hsva},
        constraint_diagram::{ConstraintDiagram, Pin, PinAxis},
        gradient_stops::{GradientStops, Stop, StopEvent},
        search_list::{SearchItem, SearchList},
        segmented::Segmented,
        slider::{Slider, SliderEvent},
    },
    icons::Icon,
    inspector::sections::labeled,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The live samples.
pub struct InspectorGallery {
    picker: Entity<ColorPicker>,
    fonts: Entity<SearchList>,
    segment: usize,
    slider: f32,
    grid: (usize, usize),
    pins: (Pin, Pin),
    stops: Vec<Stop>,
    chosen_stop: usize,
    /// A bindable field, and one bound to a variable.
    variable_fields: [Entity<Field>; 2],
    /// The select of the setting row sample.
    device: Entity<Select>,
}

impl InspectorGallery {
    /// The samples, in their starting states.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let blue = Hsva::from_rgba8(0x1F, 0x5E, 0xFF, 0xFF);
        let picker = cx.new(|cx| {
            let mut picker = ColorPicker::new(blue, window, cx);
            picker.set_swatches(
                vec![
                    blue,
                    Hsva::from_rgba8(0xF2, 0x66, 0x2B, 0xFF),
                    Hsva::from_rgba8(0x5F, 0xA8, 0x68, 0xFF),
                    Hsva::from_rgba8(0x17, 0x14, 0x0F, 0xFF),
                ],
                cx,
            );
            picker
        });
        let mut items: Vec<SearchItem> = ["Geist", "Geist Mono", "Inter"]
            .map(|family| SearchItem {
                font: Some(family.into()),
                checked: family == "Inter",
                group: Some("Fonts".into()),
                ..SearchItem::new(family)
            })
            .to_vec();
        items.push(SearchItem {
            group: Some("Colors".into()),
            swatch: Some(blue.to_hsla()),
            detail: Some("1F5EFF".into()),
            ..SearchItem::new("Brand/Primary")
        });
        let focus = window.focused(cx);
        let fonts = cx.new(|cx| SearchList::new("Search", items, window, cx));
        // The font picker focuses its search field; the gallery keeps focus.
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        let variable_fields = [
            cx.new(|cx| Field::number("W", 120., window, cx).bindable()),
            cx.new(|cx| {
                let mut field = Field::number("G", 16., window, cx).bindable();
                field.set_variable(Some("space/md".into()), cx);
                field
            }),
        ];
        let device = cx.new(|cx| Select::new(["No device", "iPhone 16", "iPad"], Some(1), cx));
        Self {
            device,
            variable_fields,
            picker,
            fonts,
            segment: 0,
            slider: 0.4,
            grid: (0, 0),
            pins: (Pin::Start, Pin::Start),
            stops: vec![
                Stop {
                    position: 0.,
                    color: blue.to_hsla(),
                },
                Stop {
                    position: 1.,
                    color: Hsva::from_rgba8(0xE0, 0x70, 0x9A, 0xFF).to_hsla(),
                },
            ],
            chosen_stop: 0,
        }
    }

    fn sample(title: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(title),
            )
            .child(content)
            .into_any_element()
    }
}

impl Render for InspectorGallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let segmented = Segmented::new("gallery-segmented")
            .icon(Icon::AutoLayoutHorizontal, "Horizontal")
            .icon(Icon::AutoLayoutVertical, "Vertical")
            .icon(Icon::AutoLayoutWrap, "Wrap")
            .selected(Some(self.segment))
            .on_change(cx.listener(|this, index: &usize, _, cx| {
                this.segment = *index;
                cx.notify();
            }));
        let slider = Slider::new("gallery-slider", self.slider)
            .thumb_color(theme.colors().text)
            .on_event(cx.listener(|this, event: &SliderEvent, _, cx| {
                if let SliderEvent::Moved { value, .. } = event {
                    this.slider = *value;
                    cx.notify();
                }
            }))
            .child(checkerboard(cx));
        let (column, row) = self.grid;
        let grid = AlignmentGrid::new("gallery-grid", Some(GridChoice::Cell(column, row)))
            .on_choose({
                let gallery = cx.entity();
                move |column, row, _, cx| {
                    gallery.update(cx, |this, cx| {
                        this.grid = (column, row);
                        cx.notify();
                    })
                }
            });
        let diagram =
            ConstraintDiagram::new("gallery-diagram", Some(self.pins.0), Some(self.pins.1)).on_pin(
                {
                    let gallery = cx.entity();
                    move |axis, pin, _, cx| {
                        gallery.update(cx, |this, cx| {
                            match axis {
                                PinAxis::Horizontal => this.pins.0 = pin,
                                PinAxis::Vertical => this.pins.1 = pin,
                            }
                            cx.notify();
                        })
                    }
                },
            );
        let stops = GradientStops::new("gallery-stops", self.stops.clone(), Some(self.chosen_stop))
            .on_event({
                let gallery = cx.entity();
                move |event, _, cx| {
                    gallery.update(cx, |this, cx| {
                        match *event {
                            StopEvent::Chosen(index) => this.chosen_stop = index,
                            StopEvent::Moved { index, position } => {
                                if let Some(stop) = this.stops.get_mut(index) {
                                    stop.position = position;
                                }
                            }
                            StopEvent::Added(position) => {
                                let color = this.stops[this.chosen_stop].color;
                                this.stops.push(Stop { position, color });
                                this.stops.sort_by(|a, b| a.position.total_cmp(&b.position));
                                this.chosen_stop = this
                                    .stops
                                    .iter()
                                    .position(|stop| stop.position == position)
                                    .unwrap_or_default();
                            }
                            StopEvent::Released | StopEvent::Cancelled => {}
                        }
                        cx.notify();
                    })
                }
            });
        let popover = |content: AnyElement| {
            div()
                .w(metrics::INSPECTOR_POPOVER_WIDTH)
                .p(metrics::SPACE_3)
                .floating(theme)
                .rounded(radius::R3)
                .child(content)
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_4)
            .child(Self::sample("Segmented control", segmented, cx))
            .child(Self::sample(
                "Variable binding (hover, bound)",
                div().flex().gap(metrics::SPACE_2).children(
                    self.variable_fields
                        .iter()
                        .map(|field| div().flex_1().child(field.clone())),
                ),
                cx,
            ))
            .child(Self::sample("Slider", slider, cx))
            .child(Self::sample(
                "Alignment grid and constraints",
                div()
                    .flex()
                    .gap(metrics::SPACE_4)
                    .child(grid)
                    .child(diagram),
                cx,
            ))
            .child(Self::sample("Gradient stops", stops, cx))
            .child(Self::sample(
                "Color picker",
                popover(self.picker.clone().into_any_element()),
                cx,
            ))
            .child(Self::sample(
                "Search list",
                popover(self.fonts.clone().into_any_element()),
                cx,
            ))
            .child(Self::sample(
                "Setting row",
                labeled("Device", self.device.clone(), cx),
                cx,
            ))
            .child(Self::sample(
                "Bound component property",
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(Icon::Component.element().text_color(theme.colors().text_2))
                    .child(
                        div()
                            .px(metrics::SPACE_1)
                            .rounded(radius::R1)
                            .bg(theme.colors().surface_active)
                            .type_style(TypeStyle::Label)
                            .text_color(theme.colors().text)
                            .child("Show badge"),
                    )
                    .child(div().flex_1())
                    .child(IconButton::new(
                        "gallery-unbind-property",
                        Icon::Unlink,
                        "Detach property",
                    )),
                cx,
            ))
            .child(Self::sample(
                "Interaction row",
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(IconButton::new(
                        "gallery-interaction",
                        Icon::Settings,
                        "Interaction",
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_style(TypeStyle::Ui)
                            .text_color(theme.colors().text)
                            .child("On click → Navigate to Details"),
                    )
                    .child(IconButton::new(
                        "gallery-interaction-remove",
                        Icon::Minus,
                        "Remove",
                    )),
                cx,
            ))
    }
}
