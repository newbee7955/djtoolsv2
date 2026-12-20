//! Read only in direct response to a capture request.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use windows_sys::Win32::{
    System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    },
    UI::Shell::{DragQueryFileW, ShellExecuteW},
};
fn paths() -> Vec<String> {
    let mut paths = Vec::new();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return paths;
        }
        let drop = GetClipboardData(15); // CF_HDROP
        if !drop.is_null() {
            for i in 0..DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0).min(200) {
                let size = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                if !(1..=32767).contains(&size) {
                    continue;
                }
                let mut path = vec![0u16; size as usize + 1];
                if DragQueryFileW(drop, i, path.as_mut_ptr(), size + 1) == size {
                    if let Ok(path) = String::from_utf16(&path[..size as usize]) {
                        paths.push(path)
                    }
                }
            }
        }
        CloseClipboard();
    }
    paths
}
impl Desktop {
    pub(super) fn pull_clip(&mut self, shot: bool, cx: &mut Ctx) -> bool {
        if !shot {
            let files = paths();
            if !files.is_empty() {
                self.queue_received_files(Action::Scan(files), cx);
                return true;
            }
        }
        if let Some(item) = cx.read_from_clipboard() {
            for entry in item.entries() {
                if let ClipboardEntry::Image(img) = entry {
                    if img.bytes.len() > 8 << 20 {
                        self.alert("请将截图裁剪到 8 MiB 以内，较大图片也可从文件收录", cx)
                    } else {
                        self.enqueue_card(Action::Image(STANDARD.encode(&img.bytes)), cx)
                    }
                    return true;
                }
            }
            if !shot {
                if let Some(body) = item.text().filter(|s| !s.trim().is_empty()) {
                    if let Some((_, data)) = body.trim().split_once(',').filter(|(head, _)| {
                        matches!(
                            *head,
                            "data:image/png;base64"
                                | "data:image/jpeg;base64"
                                | "data:image/bmp;base64"
                                | "data:image/webp;base64"
                        )
                    }) {
                        if data.len() > 11 << 20
                            || !STANDARD.decode(data).is_ok_and(|b| b.len() <= 8 << 20)
                        {
                            self.alert("图片数据无效或超过 8 MiB", cx);
                        } else {
                            self.enqueue_card(Action::Image(data.into()), cx);
                        }
                        return true;
                    }
                    if body.len() > kb::MAX_BODY_BYTES {
                        self.alert("剪贴板文本超过 2 MiB", cx);
                        return true;
                    }
                    self.enqueue_card(
                        Action::Text {
                            title: body
                                .lines()
                                .find(|s| !s.trim().is_empty())
                                .unwrap_or("剪贴板")
                                .trim()
                                .chars()
                                .take(56)
                                .collect(),
                            body,
                            private: false,
                        },
                        cx,
                    );
                    return true;
                }
            }
        }
        if !shot {
            self.alert("请先复制文本、文件或图片", cx)
        }
        false
    }
    pub(super) fn snip(&mut self, cx: &mut Ctx) {
        let previous = unsafe { GetClipboardSequenceNumber() };
        let uri: Vec<u16> = "ms-screenclip:\0".encode_utf16().collect();
        let start = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                std::ptr::null(),
                uri.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if start as isize <= 32 {
            return self.alert("无法启动 Windows 截图。可自行截图后选择剪贴板收录", cx);
        }
        self.notice = "请在 60 秒内截图，完成后将弹出收录确认卡".into();
        self.desk.capture_panel.shot = Some(previous);
        cx.notify();
        cx.spawn(async move |this, cx| {
            for _ in 0..240 {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if s.desk.capture_panel.shot != Some(previous) {
                            return true;
                        }
                        if !s.busy && unsafe { GetClipboardSequenceNumber() } != previous {
                            s.desk.capture_panel.shot = None;
                            if !s.pull_clip(true, cx) {
                                s.alert(
                                    "剪贴板已更改，未检测到截图。请重新截图或使用剪贴板收录",
                                    cx,
                                )
                            }
                            return true;
                        }
                        false
                    })
                    .unwrap_or(true)
                {
                    return;
                }
            }
            let _ = this.update(cx, |s, cx| {
                if s.desk.capture_panel.shot == Some(previous) {
                    s.desk.capture_panel.shot = None;
                    s.alert("未收到截图，已停止等待", cx)
                }
            });
        })
        .detach()
    }
}
