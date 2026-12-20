use super::*;
impl Desktop {
    pub(crate) fn tools_reply(
        &mut self,
        reply: Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(reply, Reply::Focus) {
            window.activate_window();
            return;
        }
        let stale_run = self.running && self.submitted != self.revision;
        self.busy = false;
        self.running = false;
        self.warning = false;
        if stale_run && matches!(reply, Reply::Error { .. } | Reply::Output { .. }) {
            self.alert("输入已变更，请重新运行", cx);
            return;
        }
        match reply {
            Reply::Status { status, info } => {
                let entering = !self.status.active && status.active;
                let leaving = self.status.active && !status.active;
                self.status = *status;
                self.notice = info;
                if entering {
                    self.select(self.current, window, cx);
                }
                if leaving {
                    self.clear(window, cx);
                    self.search.update(cx, |s, cx| s.set_value("", window, cx));
                }
            }
            Reply::Error { reason } => self.alert(reason, cx),
            Reply::Notice { info } => self.notice = info,
            Reply::Output {
                receipt,
                action,
                value,
            } => {
                if self.action() != action || self.submitted != self.revision {
                    self.alert("输入已变更，请重新运行", cx);
                    return;
                }
                self.receipt = Some(receipt);
                self.image = value
                    .strip_prefix("data:image/png;base64,")
                    .filter(|_| action == "qr-code")
                    .and_then(|s| STANDARD.decode(s).ok())
                    .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                self.notice = format!("已完成  ·  {} 字节", value.len());
                self.output
                    .update(cx, |s, cx| s.set_value(value, window, cx));
            }
            Reply::Saved => {
                self.receipt = None;
                self.notice = "已保存 PNG".into()
            }
            Reply::Clipboard { value } => {
                if self.submitted != self.revision {
                    self.alert("输入已变更，已取消复制", cx);
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(value));
                self.receipt = None;
                self.notice = "已复制到剪贴板".into()
            }
            Reply::Closed => window.remove_window(),
            Reply::Focus => {}
        }
        cx.notify();
    }
    pub(super) fn commands(&self) -> &[Command] {
        self.status
            .installed
            .as_ref()
            .map(|m| m.commands.as_slice())
            .unwrap_or_default()
    }
    pub(super) fn action(&self) -> &str {
        self.commands()
            .get(self.current)
            .and_then(|cmd| cmd.id.split_once('.'))
            .map(|c| c.1)
            .unwrap_or_default()
    }
    pub(crate) fn reset_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.image = None;
        self.receipt = None;
        self.output.update(cx, |s, cx| s.set_value("", window, cx));
    }
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_result(window, cx);
        for field in [&self.input, &self.extra] {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.warning = false;
        cx.notify()
    }
    pub(super) fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.current = if i < self.commands().len() { i } else { 0 };
        self.clear(window, cx);
        self.notice.clear();
        if let Some(cmd) = self.commands().get(self.current).cloned() {
            self.input
                .update(cx, |s, cx| s.set_placeholder(cmd.hint, window, cx));
            self.extra
                .update(cx, |s, cx| s.set_placeholder(cmd.extra, window, cx));
            self.example(window, cx);
        }
    }
    pub(super) fn example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cmd) = self.commands().get(self.current).cloned() {
            self.reset_result(window, cx);
            self.input
                .update(cx, |s, cx| s.set_value(cmd.example, window, cx));
            self.extra
                .update(cx, |s, cx| s.set_value(cmd.example_extra, window, cx));
            self.warning = false;
            self.notice.clear();
            cx.notify()
        }
    }
    pub(super) fn run(&mut self, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.status.active || self.busy {
            return;
        }
        if file {
            if !self.status.allow_files {
                self.alert("请先在插件中心开启所选文件权限", cx);
                return;
            }
            self.pick(Pick::Open, cx, |s, path, w, cx| {
                s.run_input(Some(path), w, cx)
            });
            return;
        }
        self.run_input(None, window, cx)
    }
    pub(super) fn run_input(
        &mut self,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = path.is_some();
        let input = if file {
            String::new()
        } else {
            self.input.read(cx).value().to_string()
        };
        let extra = self.extra.read(cx).value().to_string();
        if input.len() + extra.len() > dj_contract::INPUT_LIMIT {
            self.alert("文本总长度不能超过 256 KiB", cx);
            return;
        }
        let req = Request::Run {
            action: self.action().into(),
            input,
            extra,
            file: path,
        };
        if write(&mut Vec::new(), &req).is_err() {
            self.alert("编码后的数据过长，请减少输入", cx);
            return;
        }
        self.reset_result(window, cx);
        self.send(req, cx)
    }
}
