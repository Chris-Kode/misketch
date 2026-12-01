//! Rich typography settings: OpenType features, variable font axes, lists
//! and vertical trim.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An OpenType feature that can be turned on or off for a range of text.
///
/// Written as its OpenType tag (`liga`, `tnum`, `ss01`, …). Features a font
/// does not offer have no effect; [`super::fonts::features`] lists the ones
/// it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FontFeature {
    /// `liga` (with `clig`): standard and contextual ligatures such as
    /// "fi". On by default.
    Ligatures,
    /// `dlig`: decorative ligatures. Off by default.
    DiscretionaryLigatures,
    /// `calt`: alternates chosen by context. On by default.
    ContextualAlternates,
    /// `tnum`: figures of equal width, for columns of numbers.
    TabularFigures,
    /// `pnum`: figures of natural width.
    ProportionalFigures,
    /// `lnum`: figures of capital height.
    LiningFigures,
    /// `onum`: figures that rise and descend like lowercase letters.
    OldstyleFigures,
    /// `frac`: "1/2" drawn as a fraction.
    Fractions,
    /// `sups`: superscript glyphs.
    Superscript,
    /// `subs`: subscript glyphs.
    Subscript,
    /// `ordn`: ordinal suffixes such as "1st".
    Ordinals,
    /// `zero`: zero with a slash.
    SlashedZero,
    /// `case`: punctuation shaped to fit capitals.
    CaseSensitiveForms,
    /// `ss01`–`ss20`: a stylistic set, by number.
    StylisticSet(u8),
}

impl FontFeature {
    /// The features that exclude each other: turning one on turns the
    /// others of its group off.
    fn exclusive_with(self) -> &'static [FontFeature] {
        use FontFeature::*;
        match self {
            TabularFigures => &[ProportionalFigures],
            ProportionalFigures => &[TabularFigures],
            LiningFigures => &[OldstyleFigures],
            OldstyleFigures => &[LiningFigures],
            Superscript => &[Subscript],
            Subscript => &[Superscript],
            _ => &[],
        }
    }

    /// The OpenType tags this feature sets.
    pub(crate) fn tags(self) -> Vec<[u8; 4]> {
        use FontFeature::*;
        match self {
            Ligatures => vec![*b"liga", *b"clig"],
            StylisticSet(number) => {
                let number = number.clamp(1, 20);
                vec![[b's', b's', b'0' + number / 10, b'0' + number % 10]]
            }
            other => {
                let tag = other.to_string();
                let bytes = tag.as_bytes();
                vec![[bytes[0], bytes[1], bytes[2], bytes[3]]]
            }
        }
    }

    /// Every feature, in the order an inspector lists them.
    pub fn all() -> Vec<FontFeature> {
        use FontFeature::*;
        let mut all = vec![
            Ligatures,
            DiscretionaryLigatures,
            ContextualAlternates,
            TabularFigures,
            ProportionalFigures,
            LiningFigures,
            OldstyleFigures,
            Fractions,
            Superscript,
            Subscript,
            Ordinals,
            SlashedZero,
            CaseSensitiveForms,
        ];
        all.extend((1..=20).map(StylisticSet));
        all
    }
}

impl fmt::Display for FontFeature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use FontFeature::*;
        let tag = match self {
            Ligatures => "liga",
            DiscretionaryLigatures => "dlig",
            ContextualAlternates => "calt",
            TabularFigures => "tnum",
            ProportionalFigures => "pnum",
            LiningFigures => "lnum",
            OldstyleFigures => "onum",
            Fractions => "frac",
            Superscript => "sups",
            Subscript => "subs",
            Ordinals => "ordn",
            SlashedZero => "zero",
            CaseSensitiveForms => "case",
            StylisticSet(number) => return write!(f, "ss{:02}", number.clamp(&1, &20)),
        };
        f.write_str(tag)
    }
}

/// A tag that names no supported feature.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` is not a supported OpenType feature")]
pub struct UnknownFeature(String);

impl FromStr for FontFeature {
    type Err = UnknownFeature;

    /// Parses an OpenType tag as written by `Display` (`liga`, `ss03`, …).
    fn from_str(tag: &str) -> Result<Self, Self::Err> {
        if let Some(number) = tag.strip_prefix("ss")
            && let Ok(number) = number.parse::<u8>()
            && (1..=20).contains(&number)
        {
            return Ok(FontFeature::StylisticSet(number));
        }
        FontFeature::all()
            .into_iter()
            .find(|feature| feature.to_string() == tag)
            .ok_or_else(|| UnknownFeature(tag.to_owned()))
    }
}

/// Turns `feature` on or off in `features` (or with `None` back to the
/// font's default), turning off the features it excludes when turning it
/// on: tabular and proportional figures, lining and old-style figures,
/// superscript and subscript.
pub fn set_feature(
    features: &mut std::collections::BTreeMap<FontFeature, bool>,
    feature: FontFeature,
    value: Option<bool>,
) {
    match value {
        Some(true) => {
            for other in feature.exclusive_with() {
                features.remove(other);
            }
            features.insert(feature, true);
        }
        Some(false) => {
            features.insert(feature, false);
        }
        None => {
            features.remove(&feature);
        }
    }
}

/// A variable font axis tag, such as `wght`, `wdth`, `slnt`, `opsz` or a
/// custom axis like `GRAD`. Written as its four characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AxisTag(pub [u8; 4]);

impl AxisTag {
    /// Weight.
    pub const WEIGHT: AxisTag = AxisTag(*b"wght");
    /// Width, in percent of normal.
    pub const WIDTH: AxisTag = AxisTag(*b"wdth");
    /// Slant, in degrees.
    pub const SLANT: AxisTag = AxisTag(*b"slnt");
    /// Italic, 0 or 1.
    pub const ITALIC: AxisTag = AxisTag(*b"ital");
    /// Optical size, in points.
    pub const OPTICAL_SIZE: AxisTag = AxisTag(*b"opsz");
}

impl fmt::Display for AxisTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// An axis tag that is not four ASCII characters.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` is not a four-letter axis tag")]
pub struct InvalidAxisTag(String);

impl FromStr for AxisTag {
    type Err = InvalidAxisTag;

    fn from_str(tag: &str) -> Result<Self, Self::Err> {
        let bytes: [u8; 4] = tag
            .as_bytes()
            .try_into()
            .ok()
            .filter(|bytes: &[u8; 4]| bytes.iter().all(|byte| byte.is_ascii_graphic()))
            .ok_or_else(|| InvalidAxisTag(tag.to_owned()))?;
        Ok(AxisTag(bytes))
    }
}

macro_rules! string_serde {
    ($type:ty, $name:literal, $description:literal) => {
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = Cow::<str>::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $type {
            fn schema_name() -> Cow<'static, str> {
                $name.into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({ "type": "string", "description": $description })
            }
        }
    };
}

string_serde!(
    FontFeature,
    "FontFeature",
    "An OpenType feature tag: liga, dlig, calt, tnum, pnum, lnum, onum, frac, sups, subs, ordn, zero, case, or ss01–ss20"
);
string_serde!(
    AxisTag,
    "AxisTag",
    "A variable font axis tag: wght, wdth, slnt, ital, opsz or a custom four-letter tag"
);

/// A variable font axis a family offers, for the inspector.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct FontAxis {
    /// The axis tag.
    pub tag: AxisTag,
    /// The axis name the font gives, such as `Optical size`.
    pub name: String,
    /// Smallest value.
    pub min: f64,
    /// The value used when none is set.
    pub default: f64,
    /// Largest value.
    pub max: f64,
}

/// The kind of list a paragraph belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    /// Marked with bullets (•, ◦, ▪ by level).
    Bulleted,
    /// Numbered 1., a., i. by level, counting consecutive items.
    Numbered,
}

/// A paragraph's place in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct ListStyle {
    /// Bulleted or numbered.
    pub kind: ListKind,
    /// Nesting depth; 0 is the outermost level.
    #[serde(default)]
    pub level: u32,
}

/// The deepest list level.
pub const MAX_LIST_LEVEL: u32 = 8;

/// How the text block's vertical extent is measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LeadingTrim {
    /// Full line boxes, leading included.
    #[default]
    None,
    /// From the first line's cap height to the last line's baseline, as
    /// Figma's vertical trim.
    CapHeight,
}

/// One paragraph of a text, with its list settings, as the canvas needs for
/// Enter and Tab.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Paragraph {
    /// The paragraph's bytes in [`super::TextData::characters`], without the
    /// `\n` that ends it.
    pub range: std::ops::Range<usize>,
    /// Its list settings, if it is a list item.
    pub list: Option<ListStyle>,
}
