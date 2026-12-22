use super::*;
#[path = "studio/palette.rs"]
mod palette;
#[path = "studio/mod.rs"]
pub(crate) mod studio;
use gpui::component::scroll::ScrollableElement as _;
use gpui::rgb;
use kit::{card, col, heading as title, label, row};

fn btn(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    primary: bool,
    f: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    kit::control(id, text, kit::button(primary)).on_click(cx.listener(move |s, _, w, cx| {
        if !s.busy || s.running {
            f(s, w, cx)
        }
    }))
}
#[allow(dead_code)]
fn danger_btn(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    f: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    kit::control(id, text, kit::Kind::Danger).on_click(cx.listener(move |s, _, w, cx| {
        if !s.busy {
            f(s, w, cx)
        }
    }))
}
#[allow(dead_code)]
fn ghost_btn(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    f: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    kit::control(id, text, kit::Kind::Ghost).on_click(cx.listener(move |s, _, w, cx| {
        if !s.busy {
            f(s, w, cx)
        }
    }))
}
#[cfg(feature = "tools")]
#[path = "../../dev-toys/ui/mod.rs"]
mod developer;
#[cfg(not(feature = "tools"))]
impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "knowledge")]
        self.knowledge_layout(window.viewport_size());
        #[cfg(feature = "album")]
        self.album_layout(window.viewport_size());
        #[cfg(feature = "storage")]
        self.storage_layout(window.viewport_size());
        crate::dock::dirty(window, self.has_unsaved());
        let body = self.studio_view(cx);
        self.dialog_frame(body, window, cx)
    }
}
