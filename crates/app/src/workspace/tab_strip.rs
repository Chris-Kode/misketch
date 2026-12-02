//! The window tab strip (DESIGN.md §6, Window tabs): one tab per project
//! window tabbed with this one, under the top bar. Absent when the window
//! stands alone, which is always the case off macOS.

use gpui::{AnyElement, Context, MouseButton, SharedString, Window, div, prelude::*};

use super::Workspace;
use crate::{
    components::IconButton,
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
    window_tabs::{self, WindowTab},
};

impl Workspace {
    /// The strip of this window's tab group, or `None` when it stands alone.
    pub(super) fn render_tab_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tabs = window_tabs::group(window);
        if tabs.is_empty() {
            return None;
        }
        let colors = *Theme::of(cx).colors();
        let own_window = window.window_handle().window_id();
        let count = tabs.len();
        let strip = div()
            .flex()
            .flex_none()
            .h(metrics::ROW_HEIGHT)
            .border_b(metrics::HAIRLINE)
            .border_color(colors.rule)
            .children(tabs.into_iter().enumerate().map(|(index, tab)| {
                let title = self.tab_title(&tab, own_window, cx);
                let group: SharedString = format!("window-tab-{index}").into();
                let close_tab = tab.clone();
                let middle_close = tab.clone();
                let select_tab = tab.clone();
                div()
                    .id(group.clone())
                    .group(group.clone())
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .px(metrics::SPACE_6)
                    .when(index + 1 < count, |this| {
                        this.border_r(metrics::HAIRLINE).border_color(colors.rule)
                    })
                    .type_style(TypeStyle::Ui)
                    .map(|this| {
                        if tab.current {
                            this.bg(colors.surface_raised).text_color(colors.text)
                        } else {
                            this.text_color(colors.text_2)
                                .hover(|style| style.bg(colors.surface_hover))
                        }
                    })
                    // Tabs act on the press, as system tabs do: on macOS the
                    // release over the strip is not reliably delivered.
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        eprintln!("TABDEBUG press on tab, current {}", select_tab.current);
                        cx.stop_propagation();
                        if !select_tab.current {
                            window_tabs::select(&select_tab, cx)
                        }
                    })
                    .on_mouse_down(MouseButton::Middle, move |_, _, cx| {
                        cx.stop_propagation();
                        window_tabs::close(&middle_close, cx)
                    })
                    .child(div().truncate().child(title))
                    .child(
                        div()
                            .absolute()
                            .left(metrics::SPACE_1)
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .opacity(0.)
                            .group_hover(group, |style| style.opacity(1.))
                            // Runs before the tab's own press, which it
                            // then stops.
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                eprintln!("TABDEBUG press on close");
                                cx.stop_propagation();
                                window_tabs::close(&close_tab, cx)
                            })
                            .child(IconButton::new(
                                SharedString::from(format!("close-window-tab-{index}")),
                                Icon::Close,
                                "Close tab",
                            )),
                    )
            }));
        Some(strip.into_any_element())
    }

    /// The project name shown on `tab`: read from that window's workspace,
    /// so it is the name the project has now.
    fn tab_title(
        &self,
        tab: &WindowTab,
        own_window: gpui::WindowId,
        cx: &Context<Self>,
    ) -> SharedString {
        if tab.current {
            return self.session.read(cx).name().to_string().into();
        }
        if tab.handle.window_id() == own_window {
            return tab.title.clone();
        }
        tab.handle
            .downcast::<Workspace>()
            .and_then(|workspace| workspace.read(cx).ok())
            .map(|workspace| workspace.session.read(cx).name().to_string().into())
            .unwrap_or_else(|| tab.title.clone())
    }
}
