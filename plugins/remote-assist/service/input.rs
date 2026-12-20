//! Input belongs to one approved control session. There are no keyboard hooks.
//! A new local input timestamp preempts remote actions and releases held keys.
use super::*;
use std::collections::BTreeSet;
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

#[derive(Default)]
pub(super) struct Held {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
    last: Option<u32>,
    local_until: Option<Instant>,
}
fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as _,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}
fn mouse(flags: u32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: data,
                ..Default::default()
            },
        },
    }
}
fn button(b: u8, down: bool) -> Option<INPUT> {
    let flag = match (b, down) {
        (0, true) => MOUSEEVENTF_LEFTDOWN,
        (0, false) => MOUSEEVENTF_LEFTUP,
        (1, true) => MOUSEEVENTF_MIDDLEDOWN,
        (1, false) => MOUSEEVENTF_MIDDLEUP,
        (2, true) => MOUSEEVENTF_RIGHTDOWN,
        (2, false) => MOUSEEVENTF_RIGHTUP,
        _ => return None,
    };
    Some(mouse(flag, 0))
}
fn key(k: u16, down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: k,
                dwFlags: (if down { 0 } else { KEYEVENTF_KEYUP })
                    | (if matches!(
                        k,
                        VK_LEFT
                            | VK_RIGHT
                            | VK_UP
                            | VK_DOWN
                            | VK_DELETE
                            | VK_HOME
                            | VK_END
                            | VK_NEXT
                            | VK_PRIOR
                            | VK_INSERT
                    ) {
                        KEYEVENTF_EXTENDEDKEY
                    } else {
                        0
                    }),
                ..Default::default()
            },
        },
    }
}
fn vk(name: &str) -> Option<u16> {
    Some(match name {
        "shift" => VK_SHIFT,
        "capslock" => VK_CAPITAL,
        "ctrl" | "control" => VK_CONTROL,
        "alt" => VK_MENU,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "backspace" => VK_BACK,
        "escape" => VK_ESCAPE,
        "space" => VK_SPACE,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "insert" => VK_INSERT,
        "delete" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
            s.as_bytes()[0].to_ascii_uppercase() as u16
        }
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_punctuation() => {
            let k = unsafe { VkKeyScanW(s.as_bytes()[0] as u16) };
            if k < 0 {
                return None;
            }
            k as u16 & 255
        }
        s if s.starts_with('f') => {
            VK_F1
                + s[1..]
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (1..=12).contains(n))?
                - 1
        }
        _ => return None,
    })
}
fn emit(events: &[INPUT]) -> bool {
    !events.is_empty()
        && unsafe {
            SendInput(
                events.len() as _,
                events.as_ptr(),
                std::mem::size_of::<INPUT>() as _,
            )
        } == events.len() as u32
}
fn target_in_area(a: screen::Area) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        let mut r = windows_sys::Win32::Foundation::RECT::default();
        !foreground.is_null()
            && GetWindowRect(foreground, &mut r) != 0
            && r.left < a.x + a.w
            && r.right > a.x
            && r.top < a.y + a.h
            && r.bottom > a.y
    }
}
impl Held {
    pub fn start() -> Self {
        Self {
            last: last_input(),
            keys: Default::default(),
            buttons: Default::default(),
            local_until: None,
        }
    }
    pub fn release(&mut self) {
        let events: Vec<_> = std::mem::take(&mut self.keys)
            .into_iter()
            .map(|k| key(k, false))
            .chain(
                std::mem::take(&mut self.buttons)
                    .into_iter()
                    .filter_map(|b| button(b, false)),
            )
            .collect();
        if !events.is_empty() {
            emit(&events);
            self.last = last_input()
        }
    }
    pub fn local(&mut self) -> bool {
        if let Some(t) = last_input() {
            if self.last != Some(t) {
                self.last = Some(t);
                self.release();
                self.local_until = Some(Instant::now() + Duration::from_millis(1300));
            }
        } else {
            return true;
        }
        self.local_until.is_some_and(|d| d > Instant::now())
    }
    pub fn apply(&mut self, a: screen::Area, list: Vec<Input>) -> Result<()> {
        ensure!(list.len() <= 64, "操作频率过高");
        ensure!(screen::displays().contains(&a), "共享屏幕已变更");
        let _dpi = screen::Dpi::enter();
        for event in list {
            if matches!(event, Input::Release) {
                self.release();
                continue;
            }
            ensure!(!self.local(), "本机正在操作，远程输入已暂缓");
            let mut commands = Vec::with_capacity(2);
            if let Input::Move(x, y) | Input::Wheel(x, y, _) | Input::Button(x, y, _, _) = event {
                let (x, y) = a.point(x, y);
                unsafe {
                    let scale = |v: i32, start: i32, len: i32| {
                        ((v - start) as i64 * 65535 / (len - 1).max(1) as i64) as i32
                    };
                    let mut p = mouse(
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        0,
                    );
                    p.Anonymous.mi.dx = scale(
                        x,
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    );
                    p.Anonymous.mi.dy = scale(
                        y,
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    );
                    commands.push(p);
                }
            }
            match event {
                Input::Text(text) => {
                    ensure!(
                        target_in_area(a)
                            && self.keys.is_empty()
                            && !text.is_empty()
                            && text.encode_utf16().count() <= 256
                            && !text
                                .chars()
                                .any(|c| c.is_control() && !matches!(c, '\r' | '\t' | '\n')),
                        "文字输入目标或内容无效"
                    );
                    for unit in text.encode_utf16() {
                        for up in [false, true] {
                            commands.push(INPUT {
                                r#type: INPUT_KEYBOARD,
                                Anonymous: INPUT_0 {
                                    ki: KEYBDINPUT {
                                        wScan: unit,
                                        dwFlags: KEYEVENTF_UNICODE
                                            | if up { KEYEVENTF_KEYUP } else { 0 },
                                        ..Default::default()
                                    },
                                },
                            });
                        }
                    }
                }
                Input::Key(name, down) => {
                    let Some(k) = vk(&name) else { continue };
                    // Limit keyboard delivery to the granted monitor.
                    if down {
                        ensure!(target_in_area(a), "键盘目标不在授权屏幕");
                        self.keys.insert(k);
                    } else if !self.keys.remove(&k) {
                        continue;
                    }
                    commands.push(key(k, down))
                }
                Input::Button(_, _, b, down) => {
                    let Some(cmd) = button(b, down) else { continue };
                    if down {
                        self.buttons.insert(b);
                    } else if !self.buttons.remove(&b) {
                        continue;
                    }
                    commands.push(cmd)
                }
                Input::Wheel(_, _, delta) => commands.push(mouse(
                    MOUSEEVENTF_WHEEL,
                    delta.clamp(-960, 960) as i32 as u32,
                )),
                _ => {}
            }
            if !emit(&commands) {
                self.release();
                bail!("Windows 未接受输入，请在本机操作受保护窗口")
            }
            self.last = last_input();
        }
        Ok(())
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        self.release()
    }
}
