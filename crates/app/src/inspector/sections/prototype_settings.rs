//! Prototype settings (Prototype mode, nothing selected): the device the
//! page's prototype is presented on, the color around it, and the page's
//! flows, each with a Play button. Device and background run
//! `prototype.set_device`; Play asks the workspace to present the flow.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{Color, prototype::Flow};
use misketch_editor::commands::{DeviceInput, PrototypeSetDevice};

use super::{color_row::ColorRow, labeled, row_with};
use crate::{
    components::{IconButton, PanelSection, Select, select::SelectEvent},
    icons::Icon,
    inspector::{Edits, Inspection, Section, Write, color},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// The device presets `prototype.set_device` accepts, as (id, name). The
/// editor matches a stored device to a preset by name.
const DEVICES: [(&str, &str); 8] = [
    ("iphone_16", "iPhone 16"),
    ("iphone_16_pro_max", "iPhone 16 Pro Max"),
    ("iphone_se", "iPhone SE"),
    ("android_compact", "Android Compact"),
    ("android_medium", "Android Medium"),
    ("ipad", "iPad"),
    ("macbook_air", "MacBook Air"),
    ("desktop", "Desktop"),
];

/// The select's first option: each frame at its own size.
const NO_DEVICE: &str = "No device";

fn set_device(device: DeviceInput) -> Write {
    Write::command(PrototypeSetDevice {
        device: Some(device),
        ..PrototypeSetDevice::default()
    })
}

fn set_background(color: Color) -> Write {
    Write::command(PrototypeSetDevice {
        background: Some(color::hex(color)),
        ..PrototypeSetDevice::default()
    })
}

/// The page's presentation settings and flows.
pub struct PrototypeSettingsSection {
    edits: Edits,
    device: Entity<Select>,
    /// The stored device's name, when it is not a preset (a custom size):
    /// the select lists it last.
    custom_device: Option<SharedString>,
    shown_device: Option<Option<String>>,
    background: ColorRow<PrototypeSettingsSection>,
    flows: Vec<Flow>,
    _device_events: Subscription,
}

impl PrototypeSettingsSection {
    fn device_options(custom: Option<&SharedString>) -> Vec<SharedString> {
        std::iter::once(SharedString::from(NO_DEVICE))
            .chain(DEVICES.iter().map(|(_, name)| SharedString::from(*name)))
            .chain(custom.cloned())
            .collect()
    }
}

impl Section for PrototypeSettingsSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let device = cx.new(|cx| Select::new(Self::device_options(None), None, cx));
        let device_events = cx.subscribe_in(
            &device,
            window,
            |section: &mut Self, _, event: &SelectEvent, _, cx| {
                let SelectEvent::Changed(index) = *event;
                let input = match index {
                    0 => DeviceInput::Preset("none".into()),
                    index => match DEVICES.get(index - 1) {
                        Some((id, _)) => DeviceInput::Preset((*id).into()),
                        // The custom device is already the stored one.
                        None => return,
                    },
                };
                section.edits.commit(set_device(input), cx);
            },
        );
        Self {
            edits: edits.clone(),
            device,
            custom_device: None,
            shown_device: None,
            background: ColorRow::new(
                "prototype-background",
                edits,
                set_background,
                |section| &mut section.background,
                window,
                cx,
            ),
            flows: Vec::new(),
            _device_events: device_events,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        let page = selection.page().filter(|_| selection.is_empty());
        let Some(page) = page else {
            self.background.close();
            return false;
        };
        let settings = &page.prototype;
        let device = settings.device.as_ref().map(|device| device.name.clone());
        if self.shown_device.as_ref() != Some(&device) {
            let preset = device.as_ref().map(|name| {
                DEVICES
                    .iter()
                    .position(|(_, preset)| preset == name)
                    .map(|index| index + 1)
            });
            self.custom_device = match (&device, preset) {
                (Some(name), Some(None)) => Some(name.clone().into()),
                _ => None,
            };
            let selected = match preset {
                None => 0,
                Some(Some(index)) => index,
                Some(None) => DEVICES.len() + 1,
            };
            let options = Self::device_options(self.custom_device.as_ref());
            self.device.update(cx, |select, cx| {
                select.set_options(options, cx);
                select.set_selected(Some(selected), cx);
            });
            self.shown_device = Some(device);
        }
        // Without a background of its own the prototype shows the page's
        // canvas color around the screen.
        let canvas = color::from_hsla(Theme::of(cx).colors().canvas);
        let page_color = page.fills.iter().find_map(|paint| match paint.kind {
            misketch_core::PaintKind::Solid { color } => Some(color),
            _ => None,
        });
        self.background
            .show(settings.background.or(page_color).unwrap_or(canvas), cx);
        if self.flows != settings.flows {
            self.flows = settings.flows.clone();
            cx.notify();
        }
        true
    }
}

impl Render for PrototypeSettingsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let flows: Vec<_> = self
            .flows
            .iter()
            .enumerate()
            .map(|(index, flow)| {
                let edits = self.edits.clone();
                let start = flow.start;
                row_with(
                    [div()
                        .truncate()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(SharedString::from(flow.name.clone()))
                        .into_any_element()],
                    IconButton::new(("play-flow", index), Icon::Play, "Present flow")
                        .on_click(move |_, window, _| edits.request_play(start, window)),
                )
                .h(metrics::CONTROL_HEIGHT)
            })
            .collect();
        let empty = self.flows.is_empty().then(|| {
            div()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child("Select a top-level frame to start a flow on it.")
        });
        div()
            .child(
                PanelSection::new("Prototype settings")
                    .child(labeled("Device", self.device.clone(), cx))
                    .child(labeled(
                        "Background",
                        self.background.render(window, cx),
                        cx,
                    )),
            )
            .child(PanelSection::new("Flows").children(flows).children(empty))
    }
}
