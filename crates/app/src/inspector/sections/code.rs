//! Code (Design mode, collapsed by default): the CSS of the first selected
//! layer in mono, as `layer.css` writes it, with Copy; Copy SVG for its
//! `layer.svg` markup; and the variables the CSS uses with their values.
//! The CSS is read only while the section is open, and again only when the
//! layer or the file changes.

use gpui::{ClipboardItem, Context, IntoElement, SharedString, Window, div, prelude::*};
use misketch_core::NodeId;
use misketch_editor::commands::{LayerCssQuery, LayerSvg};

use super::row;
use crate::{
    components::{Button, ButtonKind, IconButton, PanelSection},
    icons::Icon,
    inspector::{Edits, Inspection, Section},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The CSS of one layer at one revision of the file.
struct Code {
    layer: NodeId,
    revision: u64,
    css: Vec<SharedString>,
    variables: Vec<(SharedString, SharedString)>,
}

/// Code for handoff.
pub struct CodeSection {
    edits: Edits,
    open: bool,
    layer: Option<(NodeId, u64)>,
    code: Option<Code>,
}

impl Section for CodeSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            open: false,
            layer: None,
            code: None,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        self.layer = selection
            .nodes()
            .first()
            .map(|node| (node.id(), selection.document().revision()));
        self.refresh_code(cx);
        cx.notify();
        self.layer.is_some()
    }
}

impl CodeSection {
    /// Reads the CSS when the section is open and the layer or the file
    /// changed since it was last read.
    fn refresh_code(&mut self, cx: &mut Context<Self>) {
        let Some((layer, revision)) = self.layer.filter(|_| self.open) else {
            return;
        };
        if self
            .code
            .as_ref()
            .is_some_and(|code| code.layer == layer && code.revision == revision)
        {
            return;
        }
        let result = self.edits.session().update(cx, |session, cx| {
            session.run(LayerCssQuery { layer: Some(layer) }, cx)
        });
        self.code = result.ok().map(|written| Code {
            layer,
            revision,
            css: written
                .css
                .lines()
                .map(|line| line.to_string().into())
                .collect(),
            variables: written
                .variables
                .into_iter()
                .map(|(name, value)| (name.into(), value.into()))
                .collect(),
        });
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.open = !self.open;
        self.refresh_code(cx);
        cx.notify();
    }

    fn copy_css(&self, cx: &mut Context<Self>) {
        if let Some(code) = &self.code {
            let css = code.css.join("\n");
            cx.write_to_clipboard(ClipboardItem::new_string(css));
        }
    }

    fn copy_svg(&self, cx: &mut Context<Self>) {
        let Some((layer, _)) = self.layer else {
            return;
        };
        let result = self.edits.session().update(cx, |session, cx| {
            session.run(LayerSvg { layer: Some(layer) }, cx)
        });
        match result {
            Ok(markup) => cx.write_to_clipboard(ClipboardItem::new_string(markup.svg)),
            Err(error) => eprintln!("misketch: could not write SVG for layer {layer}: {error}"),
        }
    }
}

impl Render for CodeSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let (icon, tooltip) = if self.open {
            (Icon::ChevronDown, "Hide code")
        } else {
            (Icon::ChevronRight, "Show code")
        };
        let section = PanelSection::new("Code").action(
            IconButton::new("toggle-code", icon, tooltip)
                .on_click(cx.listener(|section, _, _, cx| section.toggle(cx))),
        );
        let Some(code) = self.code.as_ref().filter(|_| self.open) else {
            return section;
        };
        let lines = code.css.iter().map(|line| div().child(line.clone()));
        let variables = code.variables.iter().map(|(name, value)| {
            div()
                .flex()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text_2)
                        .child(value.clone()),
                )
        });
        let has_variables = !code.variables.is_empty();
        section
            .child(
                div()
                    .id("css")
                    .p(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text)
                    .children(lines),
            )
            .child(row([
                Button::new("copy-css", "Copy CSS")
                    .kind(ButtonKind::Default)
                    .on_click(cx.listener(|section, _, _, cx| section.copy_css(cx)))
                    .into_any_element(),
                Button::new("copy-svg", "Copy SVG")
                    .kind(ButtonKind::Default)
                    .on_click(cx.listener(|section, _, _, cx| section.copy_svg(cx)))
                    .into_any_element(),
            ]))
            .when(has_variables, |this| {
                this.child(
                    div()
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_2)
                        .child("Variables"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(metrics::SPACE_1)
                        .type_style(TypeStyle::Label)
                        .children(variables),
                )
            })
    }
}
