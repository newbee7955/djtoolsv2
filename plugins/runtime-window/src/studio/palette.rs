//! The document renderer also serves Knowledge Base. Keep it independent
//! of the plugin host, the profile directory and the theme watcher.
pub(super) fn apply(t: dj_visual::Tokens) {
    dj_markdown::set_preview_style(dj_markdown::PreviewStyle {
        text: t.text,
        muted: t.muted,
        accent: t.accent,
        border: t.border,
        block: t.sidebar,
        highlight: t.selected,
        on_highlight: t.on_selected,
        keyword: t.success,
        number: t.warning,
        font_size: t.font_size as f32,
        radius: t.radius as f32,
    });
}
