use super::*;
use anyhow::{ensure, Result};
use image::RgbaImage;

struct Import {
    op: P,
    transfer: Option<tempfile::TempPath>,
}
impl Import {
    fn from_crop(image: &RgbaImage) -> Result<Self> {
        ensure!(
            image.width() * image.height() <= 16_777_216,
            "图片超过画布上限，请选择复制或另存"
        );
        let png = native::png(image)?;
        if png.len() <= 8 << 20 {
            return Ok(Self {
                op: P::Paste(STANDARD.encode(png)),
                transfer: None,
            });
        }
        // Keep large PNGs off the bounded view pipe. Only a confirmed crop
        // can enter this path. Drop on rejection, controller reply or exit.
        use std::io::Write;
        ensure!(png.len() <= 64 << 20, "图片过大，请选择复制或另存");
        let mut f = tempfile::Builder::new().suffix(".png").tempfile()?;
        f.write_all(&png)?;
        let path = f.into_temp_path();
        Ok(Self {
            op: P::Open(path.to_string_lossy().into_owned()),
            transfer: Some(path),
        })
    }
    fn dispatch(self, s: &mut Desktop, cx: &mut Ctx) {
        s.desk.picture_panel.transfer = self.transfer;
        s.picture_dispatch(self.op, cx);
        s.desk.picture_panel.pending_edit = Some(true);
    }
}

enum ResultAction {
    Stay,
    Close,
    Load(Import),
}
fn publish(action: Action, handle: isize, image: RgbaImage) -> Result<ResultAction> {
    match action {
        Action::Done => {
            let import = Import::from_crop(&image)?;
            native::copy(handle, &image)?;
            Ok(ResultAction::Load(import))
        }
        Action::Copy => {
            native::copy(handle, &image)?;
            Ok(ResultAction::Close)
        }
        Action::Save => Ok(if native::save(handle, &image)? {
            ResultAction::Close
        } else {
            ResultAction::Stay
        }),
        _ => unreachable!(),
    }
}

impl Overlay {
    pub(super) fn action(&mut self, action: Action, w: &mut Window, cx: &mut Ui) {
        if self.busy {
            return;
        }
        if action == Action::Cancel {
            self.clear_owner(cx);
            w.remove_window();
            return;
        }
        if self.writing.is_some() {
            self.commit_text(w, cx);
            if self.writing.is_some() {
                return;
            }
        }
        self.warning.clear();
        self.focus.focus(w, cx);
        cx.notify();
        match action {
            Action::Undo => self.sheet.undo(),
            Action::Redo => self.sheet.redo(),
            Action::Reset => {
                self.sheet.layers.clear();
                self.sheet.redo.clear();
                self.sheet.baked = None;
                self.selection = None;
            }
            Action::Full => self.selection = Some(self.sheet.base.area),
            Action::Copy | Action::Done | Action::Save | Action::Pin => {
                let Some(a) = self.selection else { return };
                let image = self.sheet.crop(a);
                self.busy = true;
                if action == Action::Pin {
                    let origin = (self.origin.0 + a.x, self.origin.1 + a.y);
                    let owner = self.owner.clone();
                    let bounds = Bounds::centered(None, size(px(320.), px(200.)), cx);
                    let task = gpui_kit::open_window(options(bounds), cx, move |w, cx| {
                        w.set_window_title("豆角 · 截图贴图");
                        native::place(w, origin, a.w(), a.h());
                        cx.new(|cx: &mut Context<Pin>| {
                            if let Some(parent) = owner.upgrade() {
                                cx.observe_release_in(&parent, w, |_, _, w, _| w.remove_window())
                                    .detach();
                            }
                            let focus = cx.focus_handle();
                            focus.focus(w, cx);
                            Pin {
                                focus,
                                sheet: Sheet::new(image),
                                error: String::new(),
                            }
                        })
                    });
                    cx.spawn_in(w, async move |this, cx| {
                        let ok = task.await.is_ok();
                        let _ = this.update_in(cx, |s, w, cx| {
                            s.busy = false;
                            if ok {
                                s.action(Action::Cancel, w, cx)
                            } else {
                                s.warning = "无法打开贴图窗口".into();
                                cx.notify()
                            }
                        });
                    })
                    .detach();
                    return;
                }
                let handle = native::handle(w);
                let (tx, rx) = async_channel::bounded(1);
                std::thread::spawn(move || {
                    use windows_sys::Win32::System::Com::{
                        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
                    };
                    let initialized = unsafe {
                        CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32)
                    } >= 0;
                    let result = publish(action, handle, image);
                    if initialized {
                        unsafe { CoUninitialize() }
                    }
                    let _ = tx.send_blocking(result);
                });
                cx.spawn_in(w, async move |this, cx| {
                    let result = rx
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("截图输出中断")));
                    let _ = this.update_in(cx, move |s, w, cx| {
                        s.busy = false;
                        cx.notify();
                        match result {
                            Err(e) => s.warning = e.to_string(),
                            Ok(ResultAction::Stay) => s.focus.focus(w, cx),
                            Ok(ResultAction::Close) => s.action(Action::Cancel, w, cx),
                            Ok(ResultAction::Load(import)) => {
                                s.clear_owner(cx);
                                w.remove_window();
                                crate::dock::reveal_registered();
                                let _ = s.owner.update(cx, move |d, cx| {
                                    if d.busy {
                                        d.alert("截图已复制，编辑器正忙，请稍后粘贴", cx)
                                    } else if d.desk.picture.width > 0 {
                                        d.confirm(
                                            "已复制截图，是否替换当前画布？未保存的内容将丢失。",
                                            cx,
                                            move |s, _, cx| import.dispatch(s, cx),
                                        )
                                    } else {
                                        import.dispatch(d, cx)
                                    }
                                });
                            }
                        }
                    });
                })
                .detach()
            }
            Action::Cancel => unreachable!(),
        }
    }
}

struct Pin {
    focus: FocusHandle,
    sheet: Sheet,
    error: String,
}
impl Render for Pin {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .cursor(CursorStyle::OpenHand)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => w.remove_window(),
                    "c" if e.keystroke.modifiers.control => {
                        let img = s.sheet.crop(s.sheet.base.area);
                        s.error = native::copy(native::handle(w), &img)
                            .err()
                            .map(|e| e.to_string())
                            .unwrap_or_default();
                        cx.notify()
                    }
                    _ => return,
                }
                cx.stop_propagation()
            }))
            .on_mouse_down(MouseButton::Left, |e, w, _| {
                if e.click_count >= 2 {
                    w.remove_window()
                } else {
                    w.start_window_move()
                }
            })
            .on_mouse_down(MouseButton::Right, |_, w, _| w.remove_window())
            .child(
                img(self.sheet.base.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .when(!self.error.is_empty(), |d| {
                d.child(kit::badge(self.error.clone()).absolute().top_0())
            })
    }
}
