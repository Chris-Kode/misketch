//! A message for Claude: text with reference images.

use std::fmt;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::{Value, json};
use thiserror::Error;

/// The largest image Claude accepts, in bytes of the encoded file.
const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// What the person sends in one message: text and zero or more reference
/// images (PNG, JPEG, WebP or GIF), which Claude sees before the text.
///
/// Text converts into a prompt, so [`crate::Session::send`] takes a `&str`
/// as well. Images are checked when they are added, so a prompt that exists
/// can always be sent:
///
/// ```ignore
/// let prompt = Prompt::new("Match this mood board")
///     .with_image_file("/Users/ana/Desktop/board.png")?
///     .with_image(pasted_bytes)?;
/// session.send(prompt)?;
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    text: String,
    images: Vec<Image>,
}

#[derive(Clone, PartialEq, Eq)]
struct Image {
    media_type: &'static str,
    bytes: Vec<u8>,
}

/// Why an image cannot be sent to Claude. The message names the file and
/// says what to do.
#[derive(Debug, Error)]
pub enum ImageError {
    /// The file could not be read.
    #[error("Could not read {}: {source}. Check that the file still exists.", path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The data is not a PNG, JPEG, WebP or GIF image.
    #[error(
        "{name} is not a PNG, JPEG, WebP or GIF image. Export it in one of those formats and add it again."
    )]
    Unsupported {
        /// The file name, or `The pasted image`.
        name: String,
    },
    /// The image is larger than Claude accepts.
    #[error(
        "{name} is {megabytes:.1} MB; Claude takes images up to 5 MB. Export it smaller and add it again."
    )]
    TooLarge {
        /// The file name, or `The pasted image`.
        name: String,
        /// Its size in megabytes.
        megabytes: f64,
    },
}

impl Prompt {
    /// A message of `text` alone.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
        }
    }

    /// The same prompt with the image file at `path` added after the images
    /// it already has. The file is read now.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read, is not a PNG, JPEG, WebP or GIF
    /// image (judged by its contents, not its extension), or is larger than
    /// 5 MB.
    pub fn with_image_file(self, path: impl AsRef<Path>) -> Result<Self, ImageError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|source| ImageError::Unreadable {
            path: path.to_owned(),
            source,
        })?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.adding(bytes, name)
    }

    /// The same prompt with an encoded image (such as one pasted from the
    /// clipboard) added after the images it already has.
    ///
    /// # Errors
    ///
    /// Fails if `bytes` are not a PNG, JPEG, WebP or GIF file, or are larger
    /// than 5 MB.
    pub fn with_image(self, bytes: Vec<u8>) -> Result<Self, ImageError> {
        self.adding(bytes, "The pasted image".to_owned())
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many images the prompt carries.
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    fn adding(mut self, bytes: Vec<u8>, name: String) -> Result<Self, ImageError> {
        let media_type =
            media_type(&bytes).ok_or_else(|| ImageError::Unsupported { name: name.clone() })?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(ImageError::TooLarge {
                name,
                megabytes: bytes.len() as f64 / (1024.0 * 1024.0),
            });
        }
        self.images.push(Image { media_type, bytes });
        Ok(self)
    }

    /// The `content` of a stream-json user message: the text alone, or the
    /// images followed by the text as content blocks.
    pub(super) fn content(&self) -> Value {
        if self.images.is_empty() {
            return Value::String(self.text.clone());
        }
        let images = self.images.iter().map(|image| {
            json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": image.media_type,
                    "data": base64::engine::general_purpose::STANDARD.encode(&image.bytes),
                },
            })
        });
        let text =
            (!self.text.trim().is_empty()).then(|| json!({ "type": "text", "text": self.text }));
        Value::Array(images.chain(text).collect())
    }
}

impl fmt::Debug for Prompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prompt")
            .field("text", &self.text)
            .field("images", &self.images.len())
            .finish()
    }
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self::new(text)
    }
}

impl From<&String> for Prompt {
    fn from(text: &String) -> Self {
        Self::new(text.clone())
    }
}

/// The media type of an encoded image, from its first bytes.
pub(crate) fn media_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}
