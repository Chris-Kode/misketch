//! The settings of the effects beyond shadows, shown in an effect's
//! popover: a blur's progressive ramp (its start radius, and where it
//! starts and ends as percentages of the layer's width and height), noise (grain colors, size, density),
//! texture (size, radius, clip to shape) and glass (light, refraction,
//! depth, dispersion, frost). Fractions show as percentages.

use gpui::{App, Context, Div, SharedString, Window, div, prelude::*};
use misketch_core::{BlurRamp, Color, Effect, Glass, Noise, NoiseMode, Texture};

use super::{Controls, effects::effect, labeled};
use crate::{
    inspector::{
        Edits, Inspection,
        bind::{Choice, NumberControl, Opt, Property, TextControl, Toggle},
        color,
    },
    theme::metrics,
};

/// A number of one kind of effect, through `part` (which answers `None`
/// for the other kinds), shown times `scale` (100 for fractions).
fn amount(index: usize, part: fn(&mut Effect) -> Option<&mut f64>, scale: f64) -> Property<f64> {
    effect(
        index,
        move |effect| part(&mut effect.clone()).map(|value| *value * scale),
        move |effect, value| {
            if let Some(part) = part(effect) {
                *part = value / scale;
            }
        },
    )
}

fn noise(effect: &mut Effect) -> Option<&mut Noise> {
    match effect {
        Effect::Noise(noise) => Some(noise),
        _ => None,
    }
}

fn texture(effect: &mut Effect) -> Option<&mut Texture> {
    match effect {
        Effect::Texture(texture) => Some(texture),
        _ => None,
    }
}

fn glass(effect: &mut Effect) -> Option<&mut Glass> {
    match effect {
        Effect::Glass(glass) => Some(glass),
        _ => None,
    }
}

fn ramp(effect: &mut Effect) -> Option<&mut BlurRamp> {
    match effect {
        Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => blur.progressive.as_mut(),
        _ => None,
    }
}

/// A color of the noise, as hex (keeping its alpha) and opacity.
fn noise_color(
    controls: &mut Controls<'_, '_, impl Sized + 'static>,
    index: usize,
    part: fn(&mut Noise) -> &mut Color,
) -> (TextControl, NumberControl) {
    let hex = controls.text(
        "#",
        effect(
            index,
            move |effect| {
                noise(&mut effect.clone()).map(|noise| SharedString::from(color::hex(*part(noise))))
            },
            move |effect, text| {
                if let Some(noise) = noise(effect) {
                    let current = *part(noise);
                    if let Some(parsed) = color::parse_hex(text, current) {
                        *part(noise) = parsed.with_alpha(current.a);
                    }
                }
            },
        ),
    );
    let opacity = controls.number_in(
        "",
        "%",
        (0., 100.),
        effect(
            index,
            move |effect| {
                noise(&mut effect.clone()).map(|noise| (part(noise).opacity() * 100.).round())
            },
            move |effect, percent| {
                if let Some(noise) = noise(effect) {
                    let alpha = (percent / 100. * 255.).round().clamp(0., 255.) as u8;
                    *part(noise) = part(noise).with_alpha(alpha);
                }
            },
        ),
    );
    (hex, opacity)
}

/// Which kind's settings show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Nothing,
    Blur,
    Noise,
    Texture,
    Glass,
}

/// The settings of blurs, noise, texture and glass for one effect.
pub(super) struct EffectKinds {
    shown: Shown,
    progressive: Toggle,
    start_radius: NumberControl,
    /// The ramp's start and end points: x, y, x, y.
    ramp_points: [NumberControl; 4],
    ramped: bool,
    noise_mode: Choice<NoiseMode>,
    grain_size: NumberControl,
    density: NumberControl,
    first_color: (TextControl, NumberControl),
    second_color: (TextControl, NumberControl),
    multi_opacity: NumberControl,
    texture_size: NumberControl,
    texture_radius: NumberControl,
    clip_to_shape: Toggle,
    glass: [(&'static str, NumberControl); 6],
}

impl EffectKinds {
    /// The settings of the effect at `index`.
    pub fn new<V: 'static>(
        index: usize,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let progressive = Toggle::checkbox(
            "Progressive",
            effect(
                index,
                |effect| match effect {
                    Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => {
                        Some(blur.progressive.is_some())
                    }
                    _ => None,
                },
                |effect, on| {
                    if let Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) = effect {
                        blur.progressive = on.then(BlurRamp::default);
                    }
                },
            ),
            edits,
        );
        let clip_to_shape = Toggle::checkbox(
            "Clip to shape",
            effect(
                index,
                |effect| texture(&mut effect.clone()).map(|texture| texture.clip_to_shape),
                |effect, clip| {
                    if let Some(texture) = texture(effect) {
                        texture.clip_to_shape = *clip;
                    }
                },
            ),
            edits,
        );
        let noise_mode = Choice::segmented(
            vec![
                Opt::new(NoiseMode::Mono, "Mono"),
                Opt::new(NoiseMode::Duo, "Duo"),
                Opt::new(NoiseMode::Multi, "Multi"),
            ],
            effect(
                index,
                |effect| noise(&mut effect.clone()).map(|noise| noise.mode),
                |effect, mode| {
                    if let Some(noise) = noise(effect) {
                        noise.mode = *mode;
                    }
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let start_radius = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            amount(
                index,
                |effect| ramp(effect).map(|ramp| &mut ramp.start_radius),
                1.,
            ),
        );
        type RampPoint = fn(&mut Effect) -> Option<&mut f64>;
        let points: [(&'static str, RampPoint); 4] = [
            ("X", |effect| ramp(effect).map(|ramp| &mut ramp.start[0])),
            ("Y", |effect| ramp(effect).map(|ramp| &mut ramp.start[1])),
            ("X", |effect| ramp(effect).map(|ramp| &mut ramp.end[0])),
            ("Y", |effect| ramp(effect).map(|ramp| &mut ramp.end[1])),
        ];
        let ramp_points = points.map(|(label, part)| {
            controls.number_in(label, "%", (0., 100.), amount(index, part, 100.))
        });
        let grain_size = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            amount(
                index,
                |effect| noise(effect).map(|noise| &mut noise.size),
                1.,
            ),
        );
        let density = controls.number_in(
            "",
            "%",
            (0., 100.),
            amount(
                index,
                |effect| noise(effect).map(|noise| &mut noise.density),
                100.,
            ),
        );
        let first_color = noise_color(&mut controls, index, |noise| &mut noise.color);
        let second_color = noise_color(&mut controls, index, |noise| &mut noise.second_color);
        let multi_opacity = controls.number_in(
            "",
            "%",
            (0., 100.),
            amount(
                index,
                |effect| noise(effect).map(|noise| &mut noise.opacity),
                100.,
            ),
        );
        let texture_size = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            amount(
                index,
                |effect| texture(effect).map(|texture| &mut texture.size),
                1.,
            ),
        );
        let texture_radius = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            amount(
                index,
                |effect| texture(effect).map(|texture| &mut texture.radius),
                1.,
            ),
        );
        type GlassPart = fn(&mut Effect) -> Option<&mut f64>;
        let parts: [(&'static str, &'static str, f64, f64, GlassPart); 6] = [
            ("Light", "°", 360., 1., |effect| {
                glass(effect).map(|glass| &mut glass.light_angle)
            }),
            ("Intensity", "%", 100., 100., |effect| {
                glass(effect).map(|glass| &mut glass.light_intensity)
            }),
            ("Refraction", "%", 100., 100., |effect| {
                glass(effect).map(|glass| &mut glass.refraction)
            }),
            ("Depth", "", f64::MAX, 1., |effect| {
                glass(effect).map(|glass| &mut glass.depth)
            }),
            ("Dispersion", "%", 100., 100., |effect| {
                glass(effect).map(|glass| &mut glass.dispersion)
            }),
            ("Frost", "", f64::MAX, 1., |effect| {
                glass(effect).map(|glass| &mut glass.frost)
            }),
        ];
        let glass = parts.map(|(label, unit, max, scale, part)| {
            (
                label,
                controls.number_in("", unit, (0., max), amount(index, part, scale)),
            )
        });
        Self {
            shown: Shown::Nothing,
            progressive,
            start_radius,
            ramp_points,
            ramped: false,
            noise_mode,
            grain_size,
            density,
            first_color,
            second_color,
            multi_opacity,
            texture_size,
            texture_radius,
            clip_to_shape,
            glass,
        }
    }

    /// Brings the settings up to date; answers whether the effect is one of
    /// these kinds.
    pub fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) -> bool {
        let blur = self.progressive.show(inspection);
        self.ramped = self.start_radius.show(inspection, window, cx);
        for point in &mut self.ramp_points {
            point.show(inspection, window, cx);
        }
        let noise = self.noise_mode.show(inspection, cx);
        for control in [
            &mut self.grain_size,
            &mut self.density,
            &mut self.first_color.1,
            &mut self.second_color.1,
            &mut self.multi_opacity,
        ] {
            control.show(inspection, window, cx);
        }
        self.first_color.0.show(inspection, window, cx);
        self.second_color.0.show(inspection, window, cx);
        let texture = self.texture_size.show(inspection, window, cx);
        self.texture_radius.show(inspection, window, cx);
        self.clip_to_shape.show(inspection);
        let mut glass = false;
        for (_, control) in &mut self.glass {
            glass |= control.show(inspection, window, cx);
        }
        self.shown = if blur {
            Shown::Blur
        } else if noise {
            Shown::Noise
        } else if texture {
            Shown::Texture
        } else if glass {
            Shown::Glass
        } else {
            Shown::Nothing
        };
        self.shown != Shown::Nothing
    }

    /// The settings of the effect's kind, to follow the blur radius (blurs)
    /// or alone (the others).
    pub fn render(&self, cx: &App) -> Div {
        let rows = div().flex().flex_col().gap(metrics::GROUP_GAP);
        // As a shadow's color: the hex taking the room, the alpha beside it.
        let color_row = |(hex, opacity): &(TextControl, NumberControl)| {
            div()
                .flex()
                .gap(metrics::SPACE_1)
                .child(div().flex_1().min_w_0().child(hex.field()))
                .child(div().w(metrics::COLOR_ALPHA_FIELD).child(opacity.field()))
        };
        match self.shown {
            Shown::Nothing => rows,
            Shown::Blur => rows
                .child(self.progressive.element("progressive-blur"))
                .when(self.ramped, |this| {
                    let [start_x, start_y, end_x, end_y] = &self.ramp_points;
                    let pair = |x: &NumberControl, y: &NumberControl| {
                        div()
                            .flex()
                            .gap(metrics::SPACE_1)
                            .child(div().flex_1().min_w_0().child(x.field()))
                            .child(div().flex_1().min_w_0().child(y.field()))
                    };
                    this.child(labeled("Start blur", self.start_radius.field(), cx))
                        .child(labeled("From", pair(start_x, start_y), cx))
                        .child(labeled("To", pair(end_x, end_y), cx))
                }),
            Shown::Noise => {
                let mode = self.noise_mode.value().copied();
                rows.child(self.noise_mode.element("noise-mode"))
                    .child(labeled("Size", self.grain_size.field(), cx))
                    .child(labeled("Density", self.density.field(), cx))
                    .when(mode != Some(NoiseMode::Multi), |this| {
                        this.child(color_row(&self.first_color))
                    })
                    .when(mode == Some(NoiseMode::Duo), |this| {
                        this.child(color_row(&self.second_color))
                    })
                    .when(mode == Some(NoiseMode::Multi), |this| {
                        this.child(labeled("Opacity", self.multi_opacity.field(), cx))
                    })
            }
            Shown::Texture => rows
                .child(labeled("Size", self.texture_size.field(), cx))
                .child(labeled("Radius", self.texture_radius.field(), cx))
                .child(self.clip_to_shape.element("clip-to-shape")),
            Shown::Glass => rows.children(
                self.glass
                    .iter()
                    .map(|(label, control)| labeled(*label, control.field(), cx)),
            ),
        }
    }
}
