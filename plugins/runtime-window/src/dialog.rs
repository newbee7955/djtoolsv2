use super::{kit, Context, Desktop, Window};
use gpui::component::scroll::ScrollableElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, Div, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    StatefulInteractiveElement, Styled,
};

type Answer = Box<dyn FnOnce(&mut Desktop, bool, &mut Window, &mut Context<Desktop>)>;
pub(crate) struct Confirmation {
    title: String,
    text: String,
    confirm_label: String,
    danger: bool,
    answer: Answer,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    accept: bool,
    opened: bool,
}
use std::ptr::null_mut;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
// Never run a Win32 modal loop inside a GPUI update. A cursor blink or
// other queued redraw can otherwise re-enter the borrowed App and abort.
impl Desktop {
    pub(crate) fn modal<T: Send + Default + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        show: impl FnOnce(isize) -> T + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            return;
        }
        let owner = unsafe { GetActiveWindow() } as isize;
        let handle = self.handle;
        let (tx, rx) = async_channel::bounded(1);
        self.busy = true;
        cx.notify();
        std::thread::spawn(move || {
            let initialized =
                unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) } >= 0;
            let picked = show(owner);
            if initialized {
                unsafe { CoUninitialize() };
            }
            let _ = tx.send_blocking(picked);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_default();
            let _ = handle.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    s.busy = false;
                    finish(s, result, w, cx);
                    cx.notify();
                });
            });
        })
        .detach();
    }
    pub fn ask_user(
        &mut self,
        text: impl Into<String>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.ask_with("操作确认", text, "确认", false, cx, f);
    }
    fn ask_with(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        confirm_label: impl Into<String>,
        danger: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy || self.pending.is_some() {
            return;
        }
        self.busy = true;
        self.pending = Some(Confirmation {
            title: title.into(),
            text: text.into(),
            confirm_label: confirm_label.into(),
            danger,
            answer: Box::new(f),
            focus: cx.focus_handle(),
            previous: None,
            accept: false,
            opened: false,
        });
        cx.notify();
    }
    fn answer_dialog(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.pending.take() else {
            return;
        };
        self.busy = false;
        if let Some(previous) = dialog.previous {
            previous.focus(w, cx);
        }
        (dialog.answer)(self, yes, w, cx);
        cx.notify();
    }
    pub(crate) fn dialog_frame(
        &mut self,
        body: impl IntoElement,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let root = div().relative().size_full().child(body);
        let Some(dialog) = &mut self.pending else {
            return root;
        };
        if !dialog.opened {
            dialog.previous = w.focused(cx);
            dialog.focus.focus(w, cx);
            dialog.opened = true;
        }
        let a = dialog.accept;
        let t = kit::tokens();
        let cancel_btn = kit::control("dialog-no", "取消", kit::Kind::Button)
            .tab_stop(false)
            .when(!a, |d| {
                d.border_color(gpui::rgb(t.focus))
                    .bg(gpui::rgb(t.hover))
            })
            .on_click(cx.listener(|s, _, w, cx| s.answer_dialog(false, w, cx)));
        let confirm_kind = if dialog.danger {
            kit::Kind::Danger
        } else {
            kit::Kind::Primary
        };
        let confirm_btn = kit::control("dialog-yes", dialog.confirm_label.clone(), confirm_kind)
            .tab_stop(false)
            .when(a, |d| {
                d.border_color(gpui::rgb(if dialog.danger {
                    t.danger
                } else {
                    t.on_button
                }))
            })
            .on_click(cx.listener(|s, _, w, cx| s.answer_dialog(true, w, cx)));
        let choices = kit::row().justify_end().child(cancel_btn).child(confirm_btn);
        let panel = kit::card()
            .w(px(460.))
            .max_w_full()
            .max_h_full()
            .child(kit::heading(dialog.title.clone()))
            .child(
                kit::col()
                    .id("confirmation-text")
                    .overflow_y_scrollbar()
                    .child(dialog.text.clone()),
            )
            .child(choices);
        root.child(
            kit::modal()
                .p_4()
                .font_family(dj_visual::FONT)
                .text_size(kit::font(0.))
                .text_color(gpui::rgb(kit::tokens().text))
                .track_focus(&dialog.focus)
                .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                    let Some(d) = s.pending.as_mut() else {
                        return;
                    };
                    let yes = d.accept;
                    match e.keystroke.key.as_str() {
                        "escape" => s.answer_dialog(false, w, cx),
                        "tab" | "left" | "right" => {
                            d.accept = !yes;
                            cx.notify();
                        }
                        "enter" | "space" if !e.is_held => s.answer_dialog(yes, w, cx),
                        _ => {}
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                }))
                .child(panel),
        )
    }
    pub fn confirm(
        &mut self,
        text: impl Into<String>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.ask_user(text, cx, move |s, yes, w, cx| {
            if yes {
                f(s, w, cx)
            }
        })
    }
    #[allow(dead_code)]
    pub fn confirm_danger(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        confirm_label: impl Into<String>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.ask_with(title, text, confirm_label, true, cx, move |s, yes, w, cx| {
            if yes {
                f(s, w, cx)
            }
        })
    }
    pub fn pick(
        &mut self,
        kind: Pick,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let initial = self.desk.download_dir().to_owned();
        self.modal(
            cx,
            move |owner| match kind {
                Pick::Directory => folder(owner),
                Pick::Open => file(owner, false, "", ""),
                Pick::Save(ext) => file(owner, true, &ext, &initial),
            },
            move |s, p, w, cx| {
                if let Some(p) = p {
                    f(s, p, w, cx)
                }
            },
        )
    }
}
pub enum Pick {
    Open,
    Directory,
    Save(String),
}
pub(crate) fn file(owner: isize, save: bool, extension: &str, initial: &str) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let filter = if save {
        wide(&format!("*.{extension}\0*.{extension}\0"))
    } else {
        wide("所有文件\0*.*\0")
    };
    let ext = wide(extension);
    let title = wide(if save {
        "保存到新文件"
    } else {
        "选择本次处理的文件"
    });
    let dir = wide(initial);
    let mut dialog = OPENFILENAMEW {
        lpstrInitialDir: if initial.is_empty() {
            null_mut()
        } else {
            dir.as_ptr()
        },
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: if save { ext.as_ptr() } else { null_mut() },
        Flags: OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | OFN_DONTADDTORECENT
            | if save { 0 } else { OFN_FILEMUSTEXIST },
        ..Default::default()
    };
    let picked = unsafe {
        dialog.hwndOwner = owner as _;
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    if picked == 0 {
        return None;
    }
    String::from_utf16(&buf[..buf.iter().position(|&x| x == 0)?]).ok()
}
pub(crate) fn folder(owner: isize) -> Option<String> {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    let name = wide("选择本次窗口的工作目录");
    let mut path = vec![0u16; 32768];
    unsafe {
        let info = BROWSEINFOW {
            hwndOwner: owner as _,
            lpszTitle: name.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            ..Default::default()
        };
        let item = SHBrowseForFolderW(&info);
        if item.is_null() {
            return None;
        }
        let ok = SHGetPathFromIDListW(item, path.as_mut_ptr());
        CoTaskMemFree(item.cast());
        if ok == 0 {
            return None;
        }
    }
    String::from_utf16(&path[..path.iter().position(|&x| x == 0)?]).ok()
}
