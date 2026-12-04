//! The design system's tokens (DESIGN.md §3–§9) and the style helpers built on
//! them.
//!
//! This is the only module in the client that holds a literal color, size or
//! duration. Everything else asks the [`Theme`] global for colors, uses the
//! constants in [`metrics`], [`radius`] and [`motion`], and styles elements
//! through the [`ThemeStyled`] extension so the same treatment is never written
//! twice.

use std::{process::Command, sync::Arc, time::Duration};

use gpui::{
    App, BoxShadow, FontFeatures, FontWeight, Global, Hsla, Pixels, Rgba, SharedString, Styled,
    Window, WindowAppearance, point, px,
};

/// The person's appearance choice, kept by the [`Theme`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppearancePreference {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

impl AppearancePreference {
    /// Every preference, in the order a picker shows them.
    pub const ALL: [AppearancePreference; 3] = [Self::System, Self::Light, Self::Dark];

    /// The preference's stable name in files and command arguments
    /// (`system`, `light`, `dark`).
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The label a picker shows for this preference.
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// The resolved chrome colors of one appearance (DESIGN.md §3).
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    /// Infinite canvas background.
    pub canvas: Hsla,
    /// Panels, top bar, toolbar.
    pub surface: Hsla,
    /// Popovers, menus, dialogs, text fields.
    pub surface_raised: Hsla,
    /// Hovered row or button.
    pub surface_hover: Hsla,
    /// Pressed, or selected row.
    pub surface_active: Hsla,
    /// Hairlines between and inside panels.
    pub rule: Hsla,
    /// Field borders, focused dividers, floating borders.
    pub rule_strong: Hsla,
    /// Primary text, icons in use.
    pub text: Hsla,
    /// Labels, secondary text, resting icons.
    pub text_2: Hsla,
    /// Placeholders and disabled states only.
    pub text_3: Hsla,
    /// Your color: your selection, focus ring, primary button, links and
    /// the tool in your hand.
    pub accent: Hsla,
    /// Your selection fill, marquee, selected row tint, focus ring halo.
    pub accent_wash: Hsla,
    /// Text on an accent fill.
    pub on_accent: Hsla,
    /// Destructive actions, errors.
    pub danger: Hsla,
    /// Conflicts, missing fonts, detached styles.
    pub warning: Hsla,
    /// Saved, published, checks passed.
    pub success: Hsla,
    /// The floating level's shadow color.
    pub shadow: Hsla,
    /// The modal scrim over everything behind a dialog.
    pub scrim: Hsla,
}

impl Colors {
    fn light() -> Self {
        Self {
            canvas: hex(0xECEBE6),
            surface: hex(0xF7F7F4),
            surface_raised: hex(0xFDFCF9),
            surface_hover: hex(0xEFEEE9),
            surface_active: hex(0xE6E4DE),
            rule: rgba(23, 20, 15, 0.12),
            rule_strong: rgba(23, 20, 15, 0.24),
            text: hex(0x17140F),
            text_2: hex(0x6B665E),
            text_3: hex(0x8A8478),
            accent: hex(0x17804A),
            accent_wash: rgba(23, 128, 74, 0.12),
            on_accent: hex(0xFFFFFF),
            danger: hex(0xC9321F),
            warning: hex(0x9A6A00),
            success: hex(0x2F7D3B),
            shadow: rgba(23, 20, 15, 0.10),
            scrim: rgba(23, 20, 15, 0.24),
        }
    }

    fn dark() -> Self {
        Self {
            canvas: hex(0x100F0A),
            surface: hex(0x1B1913),
            surface_raised: hex(0x26241E),
            surface_hover: hex(0x2E2B25),
            surface_active: hex(0x3C3935),
            rule: rgba(237, 236, 236, 0.10),
            rule_strong: rgba(237, 236, 236, 0.20),
            text: hex(0xEDECEC),
            text_2: hex(0xA8A49C),
            text_3: hex(0x76726A),
            accent: hex(0x6CC287),
            accent_wash: rgba(108, 194, 135, 0.18),
            on_accent: hex(0x100F0A),
            danger: hex(0xF0705E),
            warning: hex(0xE0B040),
            success: hex(0x6FBF7A),
            shadow: rgba(0, 0, 0, 0.45),
            scrim: rgba(23, 20, 15, 0.24),
        }
    }
}

/// An actor's presence color (DESIGN.md §3.3), the same in both themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresenceColor {
    /// `--presence-agent`, every agent's.
    Agent,
    /// `--presence-you`, yours.
    You,
}

impl PresenceColor {
    /// The fill used for this actor's cursor, tag, selection outline and
    /// markers.
    pub fn fill(self) -> Hsla {
        match self {
            Self::Agent => hex(0xF2662B),
            Self::You => hex(0x5FA868),
        }
    }

    /// The ink drawn on top of any presence fill, in both themes.
    pub fn ink() -> Hsla {
        hex(0x17140F)
    }
}

/// The type scale (DESIGN.md §4.2). Apply with [`ThemeStyled::type_style`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeStyle {
    /// The name beside the mark: UI 28/32, 500.
    Wordmark,
    /// Dialog titles, empty-state heading: UI 16/24, 500.
    Title,
    /// Thread messages, comments, dialog text: UI 13/20, 400.
    Body,
    /// Rows, menus, buttons, field text: UI 12/16, 400.
    Ui,
    /// Selected row, panel titles, primary button: UI 12/16, 500.
    UiStrong,
    /// Field labels, units, shortcuts, token names, status lines: mono 11/16.
    Label,
    /// Name tags and canvas badges: mono 11/14.
    Tag,
    /// A mono value set in field text size: mono 12/16 (numbers inside fields).
    Value,
    /// Inline code in a reply of Claude's: mono 13/20.
    Code,
}

/// The resolved font settings of one [`TypeStyle`].
#[derive(Clone, Debug)]
pub struct Font {
    /// Family name, one of the bundled families.
    pub family: SharedString,
    /// Size in pixels.
    pub size: Pixels,
    /// Line height in pixels.
    pub line_height: Pixels,
    /// 400 or 500.
    pub weight: FontWeight,
    /// OpenType features (tabular figures for mono).
    pub features: FontFeatures,
}

impl TypeStyle {
    /// The concrete font settings of this style.
    pub fn font(self) -> Font {
        let (mono, size, line_height, weight) = match self {
            Self::Wordmark => (false, 28., 32., FontWeight::MEDIUM),
            Self::Title => (false, 16., 24., FontWeight::MEDIUM),
            Self::Body => (false, 13., 20., FontWeight::NORMAL),
            Self::Ui => (false, 12., 16., FontWeight::NORMAL),
            Self::UiStrong => (false, 12., 16., FontWeight::MEDIUM),
            Self::Label => (true, 11., 16., FontWeight::NORMAL),
            Self::Tag => (true, 11., 14., FontWeight::NORMAL),
            Self::Value => (true, 12., 16., FontWeight::NORMAL),
            Self::Code => (true, 13., 20., FontWeight::NORMAL),
        };
        Font {
            family: if mono { FONT_MONO } else { FONT_UI }.into(),
            size: px(size),
            line_height: px(line_height),
            weight,
            features: if mono {
                tabular_figures()
            } else {
                FontFeatures::default()
            },
        }
    }
}

/// The UI family (DESIGN.md §4.1), bundled with the binary.
pub const FONT_UI: &str = "Geist";
/// The mono family (DESIGN.md §4.1), bundled with the binary.
pub const FONT_MONO: &str = "Geist Mono";

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// Spacing and component measures (DESIGN.md §5.1, §6, §7, §8). The scale
/// is complete even where no view uses a step yet.
#[allow(dead_code)]
pub mod metrics {
    use gpui::{Pixels, px};

    /// The 4px spacing scale: 4 / 8 / 12 / 16 / 24 / 32 / 48.
    pub const SPACE_1: Pixels = px(4.);
    /// 8px.
    pub const SPACE_2: Pixels = px(8.);
    /// 12px.
    pub const SPACE_3: Pixels = px(12.);
    /// 16px.
    pub const SPACE_4: Pixels = px(16.);
    /// 24px.
    pub const SPACE_5: Pixels = px(24.);
    /// 32px.
    pub const SPACE_6: Pixels = px(32.);
    /// 48px.
    pub const SPACE_7: Pixels = px(48.);

    /// A hairline.
    pub const HAIRLINE: Pixels = px(1.);
    /// The focus ring's halo outside the 1px accent border.
    pub const FOCUS_RING: Pixels = px(2.);

    /// Layers, menus, history rows.
    pub const ROW_HEIGHT: Pixels = px(28.);
    /// Buttons, fields, selects in panels.
    pub const CONTROL_HEIGHT: Pixels = px(24.);
    /// Buttons, fields, selects in dialogs.
    pub const CONTROL_HEIGHT_DIALOG: Pixels = px(28.);
    /// Icon glyph size.
    pub const ICON: Pixels = px(16.);
    /// Minimum hit target (icon buttons in panels).
    pub const HIT_TARGET: Pixels = px(24.);
    /// Icon buttons in the toolbar.
    pub const HIT_TARGET_TOOLBAR: Pixels = px(28.);
    /// Horizontal padding inside panels.
    pub const PANEL_PADDING: Pixels = SPACE_3;
    /// Gap between groups inside a panel section.
    pub const GROUP_GAP: Pixels = SPACE_2;
    /// The mark in the top bar (DESIGN.md §8, *Mark*).
    pub const MARK_BAR: Pixels = ICON;
    /// The mark above an empty page or an empty Agent view.
    pub const MARK_EMPTY: Pixels = SPACE_6;
    /// The mark on the welcome page and in About.
    pub const MARK_HERO: Pixels = SPACE_7;
    /// A recent project's picture on the welcome page (DESIGN.md §8,
    /// *Welcome page*).
    pub const PROJECT_PICTURE_WIDTH: Pixels = px(232.);
    /// Its height.
    pub const PROJECT_PICTURE_HEIGHT: Pixels = px(144.);
    /// The welcome page's column: three projects and the gaps between them.
    pub const WELCOME_WIDTH: Pixels = px(744.);
    /// The welcome window's opening width.
    pub const WELCOME_WINDOW_WIDTH: Pixels = px(1040.);
    /// Its opening height.
    pub const WELCOME_WINDOW_HEIGHT: Pixels = px(760.);
    /// Between the dots of the welcome page's grid.
    pub const DOT_SPACING: Pixels = SPACE_4;
    /// Where Claude's cursor sets off from, right of the mark's anchor.
    pub const ARRIVAL_FROM_X: Pixels = px(192.);
    /// And below it.
    pub const ARRIVAL_FROM_Y: Pixels = px(96.);
    /// The thumbnail well of an asset tile (DESIGN.md §8).
    pub const ASSET_THUMBNAIL: Pixels = px(64.);
    /// How far the pointer moves with the button held before a press on
    /// title bar space becomes a window move.
    pub const DRAG_THRESHOLD: Pixels = SPACE_1;
    /// Layer indent per tree level.
    pub const INDENT: Pixels = SPACE_4;

    /// Top bar height.
    pub const TOP_BAR_HEIGHT: Pixels = px(40.);
    /// Left panel default width.
    pub const LEFT_PANEL_WIDTH: Pixels = px(240.);
    /// Left panel narrowest width.
    pub const LEFT_PANEL_MIN: Pixels = px(200.);
    /// Left panel widest width.
    pub const LEFT_PANEL_MAX: Pixels = px(400.);
    /// Right panel default and narrowest width.
    pub const RIGHT_PANEL_WIDTH: Pixels = px(264.);
    /// Right panel widest width.
    pub const RIGHT_PANEL_MAX: Pixels = px(480.);
    /// The comment popover.
    pub const COMMENT_POPOVER_WIDTH: Pixels = px(264.);
    /// Most height of a comment popover's messages before they scroll.
    pub const COMMENT_MESSAGES_MAX: Pixels = px(320.);
    /// Floating toolbar height.
    pub const TOOLBAR_HEIGHT: Pixels = px(40.);
    /// Command bar width.
    pub const COMMAND_BAR_WIDTH: Pixels = px(560.);
    /// The find bar's width.
    pub const FIND_BAR_WIDTH: Pixels = px(320.);
    /// Command bar field height.
    pub const COMMAND_FIELD_HEIGHT: Pixels = px(40.);
    /// Command bar result rows shown at most.
    pub const COMMAND_RESULTS_MAX: usize = 8;
    /// Dialog width.
    pub const DIALOG_WIDTH: Pixels = px(400.);
    /// Most height of a dialog's list before it scrolls (DESIGN.md §8,
    /// *Project commands*).
    pub const DIALOG_LIST_MAX: Pixels = px(240.);
    /// Dialog inner padding.
    pub const DIALOG_PADDING: Pixels = SPACE_4;
    /// Smallest window width.
    pub const WINDOW_MIN_WIDTH: Pixels = px(960.);
    /// Smallest window height.
    pub const WINDOW_MIN_HEIGHT: Pixels = px(600.);
    /// A new project window's width.
    pub const WINDOW_DEFAULT_WIDTH: Pixels = px(1440.);
    /// A new project window's height.
    pub const WINDOW_DEFAULT_HEIGHT: Pixels = px(900.);
    /// The macOS traffic lights' diameter (a platform measure, used to
    /// center them in the top bar).
    pub const TRAFFIC_LIGHT: Pixels = px(14.);
    /// Below this window width the right panel overlays the canvas.
    pub const OVERLAY_BREAKPOINT: Pixels = px(1200.);

    /// *Jump to Claude*'s width, for keeping it on screen: its padding,
    /// marker, name and arrow.
    pub const JUMP_WIDTH: Pixels = px(96.);
    /// Actor cursor arrow size.
    pub const CURSOR: Pixels = px(16.);
    /// Name tag offset right of the cursor tip.
    pub const TAG_OFFSET_X: Pixels = px(12.);
    /// Name tag offset below the cursor tip.
    pub const TAG_OFFSET_Y: Pixels = px(14.);
    /// Name tag height.
    pub const TAG_HEIGHT: Pixels = px(18.);
    /// Name tag horizontal padding.
    pub const TAG_PADDING: Pixels = px(6.);
    /// Extra room above a row of fields when one is held by another actor,
    /// so their tag sits in the gap instead of over the row above.
    /// Tag height (18) plus its hairline (1) less the row gap (8).
    pub const HELD_TAG_CLEARANCE: Pixels = px(11.);
    /// The agent's square marker.
    pub const AGENT_MARKER: Pixels = px(6.);
    /// Avatar diameter.
    pub const AVATAR: Pixels = px(20.);
    /// Avatar presence ring.
    pub const AVATAR_RING: Pixels = px(2.);
    /// The presence bar on a layer row selected by another actor.
    pub const PRESENCE_BAR: Pixels = px(2.);
    /// Your selection's resize handles. DESIGN.md sets no handle size; this
    /// is the spacing scale's 8px step.
    pub const HANDLE: Pixels = SPACE_2;
    /// A vector anchor point while drawing or editing a path.
    pub const VECTOR_ANCHOR: Pixels = px(6.);
    /// The dot at a handle's end (vector handles, gradient and shape
    /// knobs).
    pub const HANDLE_DOT: Pixels = SPACE_1;
    /// Shape knobs (corner radius, arc, points) show only on shapes at least
    /// this large on screen, so they never crowd the resize handles.
    pub const SHAPE_KNOBS_MIN: Pixels = px(64.);
    /// Frames narrower than this on screen show no title, so a zoomed-out
    /// page is not covered in names.
    pub const FRAME_TITLE_MIN: Pixels = px(64.);
    /// How far inside the shape a knob sits: a corner-radius knob at radius
    /// 0 from its corner, the point-count knob from the top point.
    pub const KNOB_INSET: Pixels = SPACE_3;
    /// The rulers' thickness.
    pub const RULER: Pixels = CONTROL_HEIGHT;
    /// One magnified pixel in the eyedropper's loupe.
    pub const LOUPE_CELL: Pixels = SPACE_3;
    /// The loupe shows this many pixels across (odd, so one is centered).
    pub const LOUPE_CELLS: usize = 9;
    /// Prototype connection noodles' stroke.
    pub const NOODLE: Pixels = px(2.);
    /// The selected connection's noodle.
    pub const NOODLE_SELECTED: Pixels = px(4.);
    /// How close the pointer must come to a noodle to click it.
    pub const NOODLE_REACH: Pixels = SPACE_2;
    /// Length and width of a noodle's arrowhead.
    pub const NOODLE_ARROW: Pixels = SPACE_2;
    /// The connection handle's diameter; it sits this far right of the
    /// layer's edge.
    pub const CONNECTION_HANDLE: Pixels = SPACE_3;
    /// A selected segment in vector edit mode.
    pub const SEGMENT_SELECTED: Pixels = px(2.);
    /// The play icon in a flow starting point's tag.
    pub const FLOW_ICON: Pixels = SPACE_3;
    /// The border that frames the viewport in follow mode.
    pub const FOLLOW_BORDER: Pixels = px(2.);
    /// Opacity of an idle actor's parked cursor.
    pub const IDLE_CURSOR_OPACITY: f32 = 0.6;

    /// The narrowest a menu or select list gets. DESIGN.md sets no menu
    /// width; this is the left panel's minimum, so menus never look wider
    /// than the narrowest panel.
    pub const MENU_MIN_WIDTH: Pixels = LEFT_PANEL_MIN;
    /// A scrollbar thumb's thickness.
    pub const SCROLLBAR: Pixels = SPACE_1;
    /// A splitter's grab area on each side of its hairline.
    pub const SPLITTER_GRAB: Pixels = SPACE_1;
    /// A checkbox's box.
    pub const CHECKBOX: Pixels = px(12.);
    /// A color swatch inside a field.
    pub const SWATCH: Pixels = px(12.);
    /// The caret's width in text fields.
    pub const CARET: Pixels = HAIRLINE;
    /// Pixels of pointer travel per unit step when scrubbing a field label.
    pub const SCRUB_PIXELS_PER_STEP: f32 = 1.;
    /// Width of the inspector's popovers (color picker, effect details):
    /// the inspector's content width. Not in DESIGN.md.
    pub const INSPECTOR_POPOVER_WIDTH: Pixels = px(240.);
    /// Height of the color picker's saturation/brightness square. Not in
    /// DESIGN.md.
    pub const COLOR_SQUARE_HEIGHT: Pixels = px(160.);
    /// Width of the alpha field beside the color inputs. Not in DESIGN.md.
    pub const COLOR_ALPHA_FIELD: Pixels = px(72.);
    /// Label column of the inspector's setting rows (a name at the left,
    /// its control filling the rest): variable modes, scroll behavior,
    /// prototype settings and interaction details.
    pub const SETTING_LABEL: Pixels = px(72.);
    /// Height of the export preview in the inspector. Not in DESIGN.md.
    pub const EXPORT_PREVIEW_HEIGHT: Pixels = px(96.);
    /// Size of the variables dialog: room for collections and a few mode
    /// columns. Not in DESIGN.md (dialogs there are 400px wide).
    pub const VARIABLES_DIALOG_WIDTH: Pixels = px(800.);
    /// Height of the variables dialog. Not in DESIGN.md.
    pub const VARIABLES_DIALOG_HEIGHT: Pixels = px(520.);

    /// A thread row: two lines of 16px plus 4px above and below.
    pub const THREAD_ROW_HEIGHT: Pixels = px(40.);
    /// A reference image's square thumbnail.
    pub const REFERENCE_THUMBNAIL: Pixels = px(48.);
    /// Most characters of a layer's name a tag shows.
    pub const LAYER_TAG_MAX: usize = 32;
    /// The layer picker's width.
    pub const LAYER_PICKER_WIDTH: Pixels = px(240.);
    /// Rows the layer picker shows before it scrolls.
    pub const LAYER_PICKER_ROWS: usize = 8;
    /// The fewest lines of the composer's text area.
    pub const COMPOSER_LINES_MIN: usize = 2;
    /// The most lines of the composer's text area before it scrolls.
    pub const COMPOSER_LINES_MAX: usize = 8;
    /// Most reference images one message carries.
    pub const REFERENCE_IMAGES_MAX: usize = 4;
    /// The drawn square of a thumbnail's remove control; its hit
    /// target stays [`HIT_TARGET`].
    pub const REMOVE_BADGE: Pixels = px(16.);
    /// How far inside a thumbnail's top-right corner its remove control
    /// sits.
    pub const REMOVE_BADGE_INSET: Pixels = px(2.);
    /// Most characters in a thread title made from a request.
    pub const THREAD_TITLE_MAX: usize = 60;
}

/// Corner radii (DESIGN.md §5.2). `R0` documents the square default.
#[allow(dead_code)]
pub mod radius {
    use gpui::{Pixels, px};

    /// Docked panels, top bar, rows, canvas badges.
    pub const R0: Pixels = px(0.);
    /// Name tags, checkboxes, color swatches.
    pub const R1: Pixels = px(3.);
    /// Buttons, fields, row hover fills, the agent's avatar.
    pub const R2: Pixels = px(4.);
    /// Popovers, menus, dialogs, floating toolbar.
    pub const R3: Pixels = px(8.);
}

/// Motion tokens (DESIGN.md §9). `DURATION_3` and the run outline timings
/// are for the viewport and agent-run views that plug in later.
#[allow(dead_code)]
pub mod motion {
    use std::time::Duration;

    /// Hover, press, focus.
    pub const DURATION_1: Duration = Duration::from_millis(80);
    /// Popovers, menus, panel collapse, selection outline appearing.
    pub const DURATION_2: Duration = Duration::from_millis(160);
    /// Viewport moves.
    pub const DURATION_3: Duration = Duration::from_millis(240);
    /// Shortest agent cursor travel.
    pub const TRAVEL_MIN: Duration = Duration::from_millis(120);
    /// Longest agent cursor travel.
    pub const TRAVEL_MAX: Duration = Duration::from_millis(240);
    /// How long a tooltip waits before showing.
    pub const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
    /// How long a finished run's outline stays.
    pub const DONE_OUTLINE: Duration = Duration::from_millis(600);
    /// How long a `done · N changes` status stays.
    pub const DONE_STATUS: Duration = Duration::from_secs(4);
    /// How long the welcome page waits before Claude arrives.
    pub const ARRIVAL_PAUSE: Duration = Duration::from_millis(480);
    /// How long Claude's cursor travels to the mark there.
    pub const ARRIVAL_TRAVEL: Duration = Duration::from_millis(640);
    /// Popovers slide this far while fading in.
    pub const POPOVER_RISE: f32 = 4.;

    /// `cubic-bezier(0.2, 0, 0, 1)`, the one easing curve, as a function of
    /// linear progress `t` in `0..=1`.
    pub fn ease(t: f32) -> f32 {
        cubic_bezier(0.2, 0., 0., 1., t.clamp(0., 1.))
    }

    fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
        let sample = |a: f32, b: f32, s: f32| {
            let inv = 1. - s;
            3. * inv * inv * s * a + 3. * inv * s * s * b + s * s * s
        };
        // Bisection is exact enough at UI frame rates and never diverges.
        let (mut low, mut high) = (0f32, 1f32);
        for _ in 0..24 {
            let mid = (low + high) / 2.;
            if sample(x1, x2, mid) < x {
                low = mid;
            } else {
                high = mid;
            }
        }
        sample(y1, y2, (low + high) / 2.)
    }
}

/// The client's theme: the appearance preference, the resolved colors and
/// whether motion is reduced. Read it with [`Theme::of`].
pub struct Theme {
    preference: AppearancePreference,
    system_is_dark: bool,
    reduce_motion: bool,
    colors: Colors,
}

impl Global for Theme {}

impl Theme {
    /// Installs the theme, following the system appearance and honoring the
    /// platform's reduced-motion setting. Call once at startup.
    pub fn init(cx: &mut App) {
        let reduce_motion = platform_prefers_reduced_motion();
        cx.set_reduce_motion(reduce_motion);
        cx.set_global(Theme {
            preference: AppearancePreference::System,
            system_is_dark: false,
            reduce_motion,
            colors: Colors::light(),
        });
    }

    /// The installed theme.
    pub fn of(cx: &App) -> &Theme {
        cx.global::<Theme>()
    }

    /// The colors of the current appearance.
    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// Whether the dark palette is in use.
    pub fn is_dark(&self) -> bool {
        self.preference == AppearancePreference::Dark
            || (self.preference == AppearancePreference::System && self.system_is_dark)
    }

    /// The person's appearance choice.
    pub fn preference(&self) -> AppearancePreference {
        self.preference
    }

    /// Changes the appearance choice and redraws every window.
    pub fn set_preference(preference: AppearancePreference, cx: &mut App) {
        cx.global_mut::<Theme>().preference = preference;
        Self::resolve(cx);
    }

    /// Keeps the theme in step with `window`'s system appearance from now on.
    pub fn follow_system(window: &mut Window, cx: &mut App) {
        Self::apply_system_appearance(window.appearance(), cx);
        window
            .observe_window_appearance(|window, cx| {
                Self::apply_system_appearance(window.appearance(), cx)
            })
            .detach();
    }

    /// `duration`, or zero when motion is reduced (DESIGN.md §9).
    pub fn duration(&self, duration: Duration) -> Duration {
        if self.reduce_motion {
            Duration::ZERO
        } else {
            duration
        }
    }

    /// The floating level's shadow (DESIGN.md §5.3).
    pub fn floating_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.colors.shadow,
            offset: point(px(0.), px(4.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    fn apply_system_appearance(appearance: WindowAppearance, cx: &mut App) {
        let dark = matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        cx.global_mut::<Theme>().system_is_dark = dark;
        Self::resolve(cx);
    }

    fn resolve(cx: &mut App) {
        let theme = cx.global_mut::<Theme>();
        theme.colors = if theme.is_dark() {
            Colors::dark()
        } else {
            Colors::light()
        };
        cx.refresh_windows();
    }
}

/// Style helpers shared by every view. Each applies one DESIGN.md treatment.
pub trait ThemeStyled: Styled + Sized {
    /// Sets family, size, line height, weight and features of `style`.
    fn type_style(mut self, style: TypeStyle) -> Self {
        let font = style.font();
        let text = self.text_style();
        text.font_family = Some(font.family);
        text.font_size = Some(font.size.into());
        text.line_height = Some(font.line_height.into());
        text.font_weight = Some(font.weight);
        text.font_features = Some(font.features);
        self
    }

    /// The floating level: raised surface, strong hairline border, shadow and
    /// the large radius (menus, popovers, toolbar, command bar, dialogs).
    fn floating(self, theme: &Theme) -> Self {
        self.bg(theme.colors.surface_raised)
            .border_1()
            .border_color(theme.colors.rule_strong)
            .rounded(radius::R3)
            .shadow(theme.floating_shadow())
    }

    /// The docked level: flat surface (panels, top bar).
    fn docked(self, theme: &Theme) -> Self {
        self.bg(theme.colors.surface)
    }

    /// The focus treatment: 1px accent border plus a 2px accent-wash ring.
    fn focus_ring(self, theme: &Theme) -> Self {
        self.border_color(theme.colors.accent)
            .shadow(vec![BoxShadow {
                color: theme.colors.accent_wash,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: metrics::FOCUS_RING,
                inset: false,
            }])
    }
}

impl<E: Styled> ThemeStyled for E {}

fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a,
    }
    .into()
}

/// Asks the platform whether the person turned animations off. Unknown
/// platforms and failed probes mean full motion.
fn platform_prefers_reduced_motion() -> bool {
    if let Ok(value) = std::env::var("MISKETCH_REDUCE_MOTION") {
        return value != "0";
    }
    let output = if cfg!(target_os = "macos") {
        Command::new("defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .output()
    } else if cfg!(target_os = "linux") {
        Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
    } else {
        return false;
    };
    let Ok(output) = output else { return false };
    let answer = String::from_utf8_lossy(&output.stdout);
    // macOS answers `1`, GNOME answers whether animations are on.
    matches!(answer.trim(), "1" | "false")
}
