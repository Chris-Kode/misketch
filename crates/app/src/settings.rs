//! The person's preferences, shared by every window and kept in
//! `settings.json` in the config folder.
//!
//! Read them with [`Settings::get`], change them with [`Settings::change`]
//! (which saves and applies them), and react to changes with
//! `cx.observe_global::<Settings>(…)`:
//!
//! ```ignore
//! let snapping = Settings::get(cx).snap_to_pixels;
//! Settings::change(cx, |settings| settings.big_nudge = 8.);
//! ```

use std::path::PathBuf;

use gpui::{App, Global};
use misketch_agent::{Model, Thinking};
use serde_json::{Value, json};

use crate::theme::{AppearancePreference, Theme, metrics};

/// Every preference. Missing or unreadable values in the file fall back to
/// the defaults, so a damaged file never stops the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Light, dark, or following the system.
    pub appearance: AppearancePreference,
    /// How far an arrow key moves the selection, in page pixels.
    pub nudge: f64,
    /// How far Shift and an arrow key move the selection, in page pixels.
    pub big_nudge: f64,
    /// Whether moving and resizing snap to other layers' edges and centers.
    pub snap_to_layers: bool,
    /// Whether positions and sizes snap to whole pixels.
    pub snap_to_pixels: bool,
    /// The model a new thread with Claude starts with: the last one chosen
    /// anywhere.
    pub thread_model: Model,
    /// The thinking level a new thread with Claude starts with: the last
    /// one chosen anywhere.
    pub thread_thinking: Thinking,
    /// Whether a notification says when a run ends or asks while misketch
    /// is not in front.
    pub notify: bool,
    /// The right panel's width in pixels, where the person last dragged its
    /// hairline (DESIGN.md §6), between `metrics::RIGHT_PANEL_WIDTH` and
    /// `metrics::RIGHT_PANEL_MAX`.
    pub right_panel_width: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: AppearancePreference::System,
            nudge: 1.,
            big_nudge: 10.,
            snap_to_layers: true,
            snap_to_pixels: true,
            thread_model: Model::Opus,
            thread_thinking: Thinking::Medium,
            notify: true,
            right_panel_width: f32::from(metrics::RIGHT_PANEL_WIDTH),
        }
    }
}

impl Global for Settings {}

/// `width` kept within what the right panel allows.
fn panel_width(width: f32) -> f32 {
    width.clamp(
        f32::from(metrics::RIGHT_PANEL_WIDTH),
        f32::from(metrics::RIGHT_PANEL_MAX),
    )
}

impl Settings {
    /// Loads the saved preferences and applies the appearance. Call once at
    /// startup, after the theme is installed.
    pub fn init(cx: &mut App) {
        let settings = Self::load();
        Theme::set_preference(settings.appearance, cx);
        cx.set_global(settings);
    }

    /// The current preferences.
    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Changes the preferences with `change`, then applies, saves and
    /// announces them to `observe_global` observers. A failed save keeps the
    /// change for this session.
    pub fn change(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let mut settings = *Self::get(cx);
        change(&mut settings);
        settings.nudge = settings.nudge.max(0.);
        settings.big_nudge = settings.big_nudge.max(0.);
        settings.right_panel_width = panel_width(settings.right_panel_width);
        if settings == *Self::get(cx) {
            return;
        }
        if settings.appearance != Theme::of(cx).preference() {
            Theme::set_preference(settings.appearance, cx);
        }
        settings.save();
        cx.set_global(settings);
    }

    fn path() -> Option<PathBuf> {
        crate::app::config_folder().map(|folder| folder.join("settings.json"))
    }

    fn load() -> Self {
        let defaults = Self::default();
        let Some(saved) = Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return defaults;
        };
        let number = |key: &str, fallback: f64| {
            saved
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.)
                .unwrap_or(fallback)
        };
        let flag =
            |key: &str, fallback: bool| saved.get(key).and_then(Value::as_bool).unwrap_or(fallback);
        Self {
            appearance: AppearancePreference::ALL
                .into_iter()
                .find(|preference| {
                    saved.get("appearance").and_then(Value::as_str) == Some(preference.key())
                })
                .unwrap_or(defaults.appearance),
            nudge: number("nudge", defaults.nudge),
            big_nudge: number("big_nudge", defaults.big_nudge),
            snap_to_layers: flag("snap_to_layers", defaults.snap_to_layers),
            snap_to_pixels: flag("snap_to_pixels", defaults.snap_to_pixels),
            thread_model: saved
                .get("thread_model")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or(defaults.thread_model),
            thread_thinking: saved
                .get("thread_thinking")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or(defaults.thread_thinking),
            notify: flag("notify", defaults.notify),
            right_panel_width: panel_width(number(
                "right_panel_width",
                f64::from(defaults.right_panel_width),
            ) as f32),
        }
    }

    fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        let text = json!({
            "appearance": self.appearance.key(),
            "nudge": self.nudge,
            "big_nudge": self.big_nudge,
            "snap_to_layers": self.snap_to_layers,
            "snap_to_pixels": self.snap_to_pixels,
            "thread_model": self.thread_model,
            "thread_thinking": self.thread_thinking,
            "notify": self.notify,
            "right_panel_width": self.right_panel_width,
        });
        // Preferences are a convenience: if the folder is not writable the
        // change still holds until the app quits.
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).ok();
        }
        std::fs::write(path, format!("{text:#}\n")).ok();
    }
}
