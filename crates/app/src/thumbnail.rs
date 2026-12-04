//! Small pictures of work: rendered images made ready for GPUI, and what a
//! project folder looks like.

use std::path::Path;
use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::{Project, geometry::Rect, text};
use misketch_render::{Image, Renderer};

/// A rendered image as a GPU image: premultiplied BGRA, as GPUI expects.
pub fn upload(image: &Image) -> RenderImage {
    let mut bytes = image.premultiplied_rgba().to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = ImageBuffer::from_raw(image.width(), image.height(), bytes)
        .unwrap_or_else(|| ImageBuffer::new(0, 0));
    RenderImage::new(vec![ImageFrame::new(buffer)])
}

/// What a project looks like from outside.
pub struct ProjectPicture {
    /// Its first page, framed on its content; `None` for an empty page.
    pub image: Option<Arc<RenderImage>>,
    /// How many pages it has.
    pub pages: usize,
}

/// The project in `folder`, its picture `width` by `height` pixels. `None`
/// for a project that cannot be read. Reads the whole project: call it off
/// the UI thread.
pub fn of_project(folder: &Path, width: u32, height: u32) -> Option<ProjectPicture> {
    let project = Project::open(folder).ok()?;
    text::fonts::register_folder(&project.fonts_folder());
    Some(ProjectPicture {
        image: first_page(&project, width, height),
        pages: project.document().canvas_pages().len(),
    })
}

fn first_page(project: &Project, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let document = project.document();
    let page = *document.canvas_pages().first()?;
    let content = document
        .children(page)
        .iter()
        .map(|layer| document.world_bounds(*layer))
        .reduce(|all, bounds| all.union(bounds))?;
    // A margin, then widened or heightened to the picture's shape.
    let margin = content.width().max(content.height()) / 16.;
    let content = content.inflate(margin, margin);
    let shape = f64::from(width) / f64::from(height);
    let size = if content.width() / content.height() > shape {
        (content.width(), content.width() / shape)
    } else {
        (content.height() * shape, content.height())
    };
    let area = Rect::from_center_size(content.center(), size);
    let renderer = Renderer::new(project.assets().clone());
    let image = renderer.render_area(document, page, area, f64::from(width) / area.width());
    Some(Arc::new(upload(&image)))
}
