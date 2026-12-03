//! What a person sends Claude: text with any layer tags in it, and up to
//! four reference images. Callers build a [`Request`]; the agent keeps it
//! in the thread and turns it into Claude's prompt.

use std::fmt;
use std::path::Path;

use misketch_agent::{ImageError, Prompt};
use misketch_core::NodeId;
use misketch_editor::Editor;

use super::tags::{self, LayerTag};

/// Most images one message carries (DESIGN.md §8, *Reference image*).
pub const MAX_IMAGES: usize = crate::theme::metrics::REFERENCE_IMAGES_MAX;

/// What the person asks, as the composer, the command bar or a quick action
/// builds it. Images are checked when they are attached, so a request that
/// exists can always be sent.
///
/// ```ignore
/// let mut request = Request::about(editor, &selection, "Match this mood board");
/// request.attach_file(&dropped_path)?; // a toast shows the error's text
/// agent.update(cx, |agent, cx| agent.start_thread(Origin::ThreadPanel, request, cx));
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// The text as written, its layer tags included.
    pub text: String,
    /// The tags in the text, in text order. Claude is told about the layers
    /// they name.
    pub tags: Vec<LayerTag>,
    images: Vec<Attachment>,
}

/// A reference image attached to a [`Request`].
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    name: String,
    bytes: Vec<u8>,
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

impl Attachment {
    /// The file name it was dropped as, or `Pasted image`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The encoded image (PNG, JPEG, GIF or WebP), for a thumbnail.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Why an image could not be attached. Its text is the toast (DESIGN.md
/// §10).
#[derive(Debug)]
pub enum AttachError {
    /// The request already carries [`MAX_IMAGES`] images.
    TooMany,
    /// The file is not a PNG, JPEG, GIF or WebP image.
    NotAnImage,
    /// The file could not be read, or is larger than Claude takes.
    Unusable(ImageError),
}

impl fmt::Display for AttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttachError::TooMany => {
                f.write_str("A message takes up to 4 images. Remove one to add another.")
            }
            AttachError::NotAnImage => {
                f.write_str("Only PNG, JPEG, GIF and WebP images can go with a message.")
            }
            AttachError::Unusable(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AttachError {}

impl From<ImageError> for AttachError {
    fn from(error: ImageError) -> Self {
        match error {
            ImageError::Unsupported { .. } => AttachError::NotAnImage,
            error => AttachError::Unusable(error),
        }
    }
}

impl Request {
    /// A request of `text` alone.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// A request of `words` about `layers`, which it names in tags before
    /// them.
    pub fn about(editor: &Editor, layers: &[NodeId], words: &str) -> Self {
        let mut request = Self::default();
        for layers in tags::offered(layers) {
            if let Some(tag) = tags::words_for(editor, &layers) {
                let start = request.text.len();
                request.text.push_str(&tag);
                request.tags.push(LayerTag {
                    start,
                    end: request.text.len(),
                    layers,
                });
                request.text.push(' ');
            }
        }
        request.text.push_str(words);
        request
    }

    /// Attaches the image file at `path` (dropped on the Agent tab),
    /// after the images already attached. The file is read now.
    ///
    /// # Errors
    ///
    /// Fails if the request already has 4 images, or the file cannot be
    /// read, is not a PNG, JPEG, GIF or WebP image (judged by its contents),
    /// or is larger than 5 MB.
    pub fn attach_file(&mut self, path: &Path) -> Result<(), AttachError> {
        self.check_room()?;
        let bytes = std::fs::read(path).map_err(|source| ImageError::Unreadable {
            path: path.to_owned(),
            source,
        })?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.attach(name, bytes)
    }

    /// Attaches an encoded image pasted into the composer, after the images
    /// already attached.
    ///
    /// # Errors
    ///
    /// Fails if the request already has 4 images, or `bytes` are not a PNG,
    /// JPEG, GIF or WebP file, or are larger than 5 MB.
    pub fn attach_pasted(&mut self, bytes: Vec<u8>) -> Result<(), AttachError> {
        self.check_room()?;
        self.attach("Pasted image".to_owned(), bytes)
    }

    /// Removes the image at `index`; nothing happens if there is none.
    pub fn remove_image(&mut self, index: usize) {
        if index < self.images.len() {
            self.images.remove(index);
        }
    }

    /// The attached images, in order.
    pub fn images(&self) -> &[Attachment] {
        &self.images
    }

    /// Takes the attached images out of the request, in order.
    pub(super) fn take_images(&mut self) -> Vec<Attachment> {
        std::mem::take(&mut self.images)
    }

    /// Whether there is nothing to send: no text and no image.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty()
    }

    fn check_room(&self) -> Result<(), AttachError> {
        if self.images.len() >= MAX_IMAGES {
            return Err(AttachError::TooMany);
        }
        Ok(())
    }

    fn attach(&mut self, name: String, bytes: Vec<u8>) -> Result<(), AttachError> {
        // The prompt's own check, so what is attached is what Claude takes.
        let checked = Prompt::new(String::new()).with_image(bytes.clone());
        if let Err(error) = checked {
            return Err(match error {
                ImageError::TooLarge { megabytes, .. } => {
                    AttachError::Unusable(ImageError::TooLarge { name, megabytes })
                }
                error => error.into(),
            });
        }
        self.images.push(Attachment { name, bytes });
        Ok(())
    }
}
