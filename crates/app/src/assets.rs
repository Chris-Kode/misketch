//! Everything the client ships inside its binary: the bundled fonts (Geist and
//! Geist Mono, SIL Open Font License, see `assets/fonts/OFL.txt`) and the icon
//! set. Nothing is read from disk at run time.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

use crate::icons;

const FONTS: [&[u8]; 3] = [
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
];

/// The asset source the application is built with. Serves `icons/<name>.svg`.
pub struct Assets;

impl Assets {
    /// Registers the bundled fonts with the text system.
    ///
    /// # Panics
    ///
    /// Panics if the text system rejects the embedded font files, which would
    /// mean the binary itself is broken.
    pub fn load_fonts(cx: &App) {
        let fonts = FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
        cx.text_system()
            .add_fonts(fonts)
            .expect("the bundled fonts should load");
    }
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let document = path
            .strip_prefix(icons::ICON_DIRECTORY)
            .and_then(|file| file.strip_suffix(".svg"))
            .and_then(icons::svg_document);
        Ok(document.map(|svg| Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.trim_end_matches('/') != icons::ICON_DIRECTORY.trim_end_matches('/') {
            return Ok(Vec::new());
        }
        Ok(icons::Icon::ALL
            .iter()
            .map(|icon| SharedString::from(format!("{}.svg", icon.name())))
            .collect())
    }
}
