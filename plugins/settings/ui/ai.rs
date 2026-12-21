//! Trusted global settings. The model form is the only place to edit API keys.
use super::*;
use dj_studio::ai::{
    self as api, Draft, EmbeddingMode as ModeAI, Op as Action, Provider as Profile, Roles,
};
mod providers;
mod roles;
#[cfg(test)]
mod tests;
mod usage;

pub(crate) struct Panel {
    tab: usize,
    fields: std::collections::HashMap<&'static str, Entity<InputState>>,
    editing: Option<Profile>,
    remove_key: bool,
    chooser: Option<&'static str>,
    last: Option<Roles>,
    draft: Roles,
    history_limit: usize,
    model_limit: usize,
    generation: u64,
    filter: String,
    pub(crate) downloading_model: Option<String>,
}
fn parameter<T: std::str::FromStr>(s: &str, name: &str) -> Result<Option<T>, String> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    if s.trim().parse::<f32>().is_ok_and(|x| !x.is_finite()) {
        return Err(format!("{name}必须是有限数值"));
    }
    s.trim()
        .parse()
        .map(Some)
        .map_err(|_| format!("{name}格式不正确"))
}
fn key_edit(s: &str, remove: bool) -> Result<Option<String>, String> {
    let s = s.trim();
    if remove && !s.is_empty() {
        return Err("清除旧密钥时，请将密钥输入框留空".into());
    }
    Ok((remove || !s.is_empty()).then(|| s.to_owned()))
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = std::collections::HashMap::new();
        for (id, prompt) in [
            ("name", "如 工作助手"),
            ("base", "https://api.example.com/v1"),
            ("key", "编辑时留空保留原密钥"),
            ("model", "模型 ID，可手动填写"),
            ("timeout", "5 – 300"),
            ("temp", "0 – 2"),
            ("tokens", "服务默认"),
            ("top", "0 – 1"),
            ("ollama", "http://127.0.0.1:11434"),
            ("embedding", "如 bge-m3"),
            ("filter", "按模型 ID 筛选"),
        ] {
            fields.insert(
                id,
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(prompt)
                        .masked(id == "key")
                }),
            );
        }
        Self {
            tab: 0,
            fields,
            editing: None,
            remove_key: false,
            chooser: None,
            last: None,
            draft: Roles::default(),
            history_limit: 20,
            model_limit: 12,
            generation: 0,
            filter: String::new(),
            downloading_model: None,
        }
    }
    fn text(&self, id: &str, cx: &App) -> String {
        self.fields[id].read(cx).value().to_string()
    }
    fn set(&self, id: &str, v: &str, w: &mut Window, cx: &mut Ctx) {
        self.fields[id].update(cx, |f, cx| f.set_value(v.to_owned(), w, cx));
    }
    fn forget_key(&mut self, w: &mut Window, cx: &mut Ctx) {
        // Replacing the field also drops its undo stack.
        self.fields.insert(
            "key",
            cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("编辑时留空保留原密钥")
                    .masked(true)
            }),
        );
        self.remove_key = false;
    }
    fn line(&self, id: &str, label: &'static str) -> Div {
        col()
            .flex_1()
            .gap_1()
            .child(hint(label))
            .child(kit::input(&self.fields[id]))
    }
    fn as_draft(&self, cx: &App) -> Result<Draft, String> {
        let mut p = self
            .editing
            .clone()
            .ok_or_else(|| "请先选择模型".to_string())?;
        p.name = self.text("name", cx);
        p.model = self.text("model", cx);
        p.base_url = self.text("base", cx);
        p.timeout_secs = parameter(&self.text("timeout", cx), "超时")?.unwrap_or(60);
        p.temperature = parameter(&self.text("temp", cx), "温度")?;
        p.max_tokens = parameter(&self.text("tokens", cx), "最大输出")?;
        p.top_p = parameter(&self.text("top", cx), "Top P")?;
        let key = key_edit(&self.text("key", cx), self.remove_key)?;
        Ok(Draft { provider: p, key })
    }
}
fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(kit::font(2.))
        .child(text.into())
}
impl Desktop {
    /// Called on navigation and close as well as switching away from model editing.
    pub(crate) fn clear_ai_secrets(&mut self, w: &mut Window, cx: &mut Ctx) {
        let panel = &mut self.desk.ai_panel;
        if panel.editing.is_some() {
            panel.forget_key(w, cx);
            cx.notify();
        }
    }
    fn send_ai(&mut self, action: Action, cx: &mut Ctx) {
        self.desk.ai.notice.clear();
        self.request(Op::Ai(Box::new(action)), None, cx);
    }
    pub(crate) fn received_ai(&mut self, w: &mut Window, cx: &mut Ctx) {
        let ai = &self.desk.ai;
        let panel = &mut self.desk.ai_panel;
        if panel.last.as_ref() != Some(&ai.roles) {
            panel.last = Some(ai.roles.clone());
            panel.draft = ai.roles.clone();
            panel.set("ollama", &ai.roles.ollama_url, w, cx);
            panel.set("embedding", &ai.roles.ollama_model, w, cx);
        }
        if !ai.saved.is_empty() {
            panel.forget_key(w, cx);
            panel.editing = None;
        }
        if !ai.models.is_empty() {
            panel.filter.clear();
            panel.model_limit = 12;
            panel.set("filter", "", w, cx);
        }
        panel.generation += 1;
        panel.history_limit = 20;
        panel.chooser = None;
        cx.notify();
    }
    pub(crate) fn ai_tab(&mut self, tab: usize, cx: &mut Ctx) {
        let panel = &mut self.desk.ai_panel;
        panel.tab = tab.min(3);
        panel.generation += 1;
        panel.history_limit = 20;
        panel.chooser = None;
        self.desk.ai.notice.clear();
        cx.notify();
    }
    pub(super) fn ai_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let ai = &self.desk.ai;
        let panel = &self.desk.ai_panel;
        let mut tabs = row().flex_wrap().flex_none().gap_1();
        for (i, label) in ["模型管理", "角色与场景", "向量模型", "用量记录"]
            .into_iter()
            .enumerate()
        {
            tabs = tabs.child(small(
                cx,
                format!("ai-tab-{i}"),
                label,
                panel.tab == i,
                move |s, w, cx| {
                    if i != 0 && s.desk.ai_panel.tab == 0 {
                        s.clear_ai_secrets(w, cx);
                    }
                    s.ai_tab(i, cx)
                },
            ));
        }
        tabs = tabs.child(div().flex_1()).child(small(
            cx,
            "ai-refresh",
            "刷新",
            false,
            |s, _, cx| s.send_ai(Action::Refresh, cx),
        ));
        let mut page = col().flex_1().gap_3().child(tabs);
        if !ai.notice.is_empty() {
            let (bg, fg) = if ai.failed {
                (kit::warning_bg(), rgb(kit::tokens().danger))
            } else {
                (kit::tokens().selected, gpui::rgb(kit::tokens().accent))
            };
            page = page.child(
                label(ai.notice.clone())
                    .flex_none()
                    .px_3()
                    .py_2()
                    .bg(rgb(bg))
                    .text_color(fg)
                    .rounded(kit::radius()),
            );
        }
        let body = match panel.tab {
            1 => self.ai_roles(cx),
            2 => self.ai_vectors(cx),
            3 => self.ai_usage(cx),
            _ if panel.editing.is_some() => self.ai_editor(cx),
            _ => self.ai_providers(cx),
        };
        page.child(
            col()
                .overflow_y_scrollbar()
                .id(format!(
                    "ai-scroll-{}-{}",
                    panel.tab,
                    panel.editing.is_some()
                ))
                .flex_1()
                .child(body.flex_none().pb_5()),
        )
    }
}

use gpui::component::scroll::ScrollableElement as _;
