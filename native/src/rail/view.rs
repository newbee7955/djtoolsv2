use super::*;
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Hit {
    #[default]
    None,
    Toggle,
    Search,
    Resize,
    Entry(usize),
}
pub(super) struct Line {
    pub y: i32,
    pub h: i32,
    pub entry: Option<usize>,
    pub label: &'static str,
    pub pinned: bool,
    pub fixed: bool,
}
#[derive(Default)]
pub(super) struct View {
    pub hwnd: HWND,
    pub edit: HWND,
    pub query: String,
    pub hover: Hit,
    pub press: Hit,
    pub start: (i32, i32),
    pub dragging: bool,
    pub cursor: Option<usize>,
    pub scroll: i32,
    pub mouse: (i32, i32),
    pub lines: Vec<Line>,
    pub top: i32,
    pub bottom: i32,
    pub max: i32,
    pub width: i32,
    pub height: i32,
    pub compact: bool,
    pub popup: bool,
    pub host_update: bool,
    pub dpi: i32,
}
impl View {
    pub fn u(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }
    pub fn update_badge_rect(&self, row_y: i32, row_h: i32, open_dot: bool) -> Option<RECT> {
        if self.popup || !self.host_update || self.compact {
            return None;
        }
        let right = self.width - self.u(if open_dot { 36 } else { 18 });
        let cy = row_y + row_h / 2;
        let half_h = self.u(10);
        Some(RECT {
            left: right - self.u(36),
            top: cy - half_h,
            right,
            bottom: cy + half_h,
        })
    }
    pub fn entry_hint(&self, item: &Item) -> String {
        let suffix = match item.status {
            Status::Disabled => " · 未安装或已停用",
            Status::Failed => " · 加载失败",
            Status::Detached => " · 独立窗口",
            Status::Open => " · 已打开",
            Status::Loading => " · 加载中",
            _ => "",
        };
        let update = if !self.popup && item.id == dj_native::SETTINGS && self.host_update {
            " · 发现主程序新版本"
        } else {
            ""
        };
        format!("{}{suffix}{update}", item.title)
    }
    pub fn build(&mut self, items: &[Item], prefs: &Preferences, area: RECT, dpi: i32) {
        self.dpi = dpi;
        self.width = area.right;
        self.height = area.bottom;
        self.compact = !self.popup && prefs.collapsed;
        let row = self.u(paint::tokens().row_height);
        let header = self.u(if self.compact { 14 } else { 30 });
        self.top = self.u(if self.popup { 60 } else { 94 });
        self.bottom = (self.height
            - if self.popup {
                self.u(34)
            } else {
                row * 2 + self.u(14)
            })
        .max(self.top);
        let mut y = self.top;
        self.lines.clear();
        let mut append = |entry: Option<usize>, label: &'static str, pinned| {
            let h = if entry.is_some() { row } else { header };
            self.lines.push(Line {
                y,
                h,
                entry,
                label,
                pinned,
                fixed: false,
            });
            y += h;
        };
        if self.popup || !self.query.is_empty() {
            let mut results: Vec<_> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.enabled()
                        && matches(&item.index, &self.query)
                        && (self.popup
                            || item.movable()
                            || matches!(item.command, Target::Install(..))
                            || matches!(item.command, Target::Action(..)))
                })
                .collect();
            let recency = |item: &Item| {
                prefs
                    .recent
                    .iter()
                    .position(|id| id == &item.id)
                    .unwrap_or(usize::MAX)
            };
            if self.query.is_empty() {
                results.sort_by_key(|(_, item)| {
                    (matches!(item.command, Target::Action(..)), recency(item))
                });
                let mut previous = "";
                for (i, item) in results {
                    let group = if matches!(item.command, Target::Action(..)) {
                        "快捷动作"
                    } else if recency(item) != usize::MAX {
                        "最近使用"
                    } else {
                        "全部插件"
                    };
                    if group != previous {
                        append(None, group, false);
                        previous = group;
                    }
                    append(Some(i), "", false)
                }
            } else {
                results.sort_by_key(|(_, item)| {
                    (
                        !item.title.to_lowercase().contains(&self.query),
                        matches!(item.command, Target::Action(..)),
                        recency(item),
                    )
                });
                append(
                    None,
                    if results.is_empty()
                        && !items
                            .iter()
                            .any(|i| i.enabled() && matches(&i.index, &self.query))
                    {
                        "没有匹配项"
                    } else {
                        "搜索结果"
                    },
                    false,
                );
                for (i, _) in results {
                    append(Some(i), "", false)
                }
            }
        } else if !items.iter().any(Item::movable)
            && items
                .iter()
                .any(|i| matches!(i.command, Target::Install(_)))
        {
            append(None, "安装后，插件会显示在这里", false);
        } else {
            for (pinned, list, label) in [
                (true, &prefs.pinned, "常用置顶"),
                (false, &prefs.order, "全部插件"),
            ] {
                append(None, label, pinned);
                for id in list {
                    if let Some(i) = items
                        .iter()
                        .position(|item| item.movable() && &item.id == id)
                    {
                        append(Some(i), "", pinned)
                    }
                }
            }
        }
        self.max = (y - self.bottom).max(0);
        self.scroll = self.scroll.clamp(0, self.max);
        for l in &mut self.lines {
            l.y -= self.scroll;
        }
        if !self.popup {
            for (slot, id) in ["", "settings"].iter().enumerate() {
                let entry = items
                    .iter()
                    .position(|x| x.id == *id && !matches!(x.command, Target::Action(..)));
                if entry.is_some() {
                    self.lines.push(Line {
                        y: self.bottom + self.u(6) + row * slot as i32,
                        h: row,
                        entry,
                        label: "",
                        pinned: false,
                        fixed: true,
                    })
                }
            }
        }
        if self.cursor.is_none() || !self.lines.iter().any(|l| l.entry == self.cursor) {
            self.cursor = self.lines.iter().filter_map(|l| l.entry).find(|&i| {
                items[i].enabled()
                    && (self.popup
                        || self.query.is_empty()
                        || matches(&items[i].index, &self.query))
            });
        }
    }
    pub fn move_scroll(&mut self, delta: i32) -> bool {
        let next = self.scroll.saturating_add(delta).clamp(0, self.max);
        if next == self.scroll {
            return false;
        }
        for l in self.lines.iter_mut().filter(|l| !l.fixed) {
            l.y += self.scroll - next
        }
        self.scroll = next;
        true
    }
    pub fn navigate(&mut self, items: &[Item], key: usize) {
        let ids: Vec<_> = self
            .lines
            .iter()
            .filter_map(|l| l.entry)
            .filter(|&i| items[i].enabled() && matches(&items[i].index, &self.query))
            .collect();
        if ids.is_empty() {
            return;
        }
        let pos = ids
            .iter()
            .position(|&i| Some(i) == self.cursor)
            .unwrap_or(0);
        let end = ids.len() - 1;
        let at = match key {
            36 => 0,
            35 => end,
            38 => pos.saturating_sub(1),
            _ => (pos + 1).min(end),
        };
        self.cursor = Some(ids[at]);
        if let Some(l) = self
            .lines
            .iter()
            .find(|l| l.entry == self.cursor && !l.fixed)
        {
            self.move_scroll((l.y - self.top).min(0) + (l.y + l.h - self.bottom).max(0));
        }
    }
    pub fn hit(&self, x: i32, y: i32) -> Hit {
        if x < 0 || x >= self.width || y < 0 || y >= self.height {
            return Hit::None;
        }
        if !self.popup && x >= self.width - self.u(5) {
            return Hit::Resize;
        }
        if !self.popup && y < self.u(46) {
            return Hit::Toggle;
        }
        if y < self.top {
            return Hit::Search;
        }
        for l in &self.lines {
            if (l.fixed || y < self.bottom) && y >= l.y && y < l.y + l.h {
                return l.entry.map(Hit::Entry).unwrap_or_default();
            }
        }
        Hit::None
    }
    pub fn can_drag(&self) -> bool {
        !self.popup
            && self.query.is_empty()
            && matches!(self.press,Hit::Entry(i) if self.lines.iter().any(|l|l.entry==Some(i)&&!l.fixed))
    }
    pub fn drop_slot(&self) -> Option<(bool, Option<usize>, i32)> {
        let (x, y) = self.mouse;
        if !self.dragging || x < 0 || x >= self.width || y < self.top || y >= self.bottom {
            return None;
        }
        let mut pinned = true;
        let mut edge = self.top;
        for l in self.lines.iter().filter(|l| !l.fixed) {
            if l.entry.is_none() {
                if y < l.y + l.h / 2 {
                    return Some((pinned, None, edge));
                }
                pinned = l.pinned;
            } else if y < l.y + l.h / 2 {
                return Some((pinned, l.entry, l.y));
            }
            edge = l.y + l.h;
        }
        Some((pinned, None, edge))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn build(dpi: i32) -> (View, Vec<Item>, Preferences) {
        let mut items: Vec<_> = (0..14)
            .map(|i| Item {
                id: i.to_string(),
                title: i.to_string(),
                icon: "plugin".into(),
                index: i.to_string(),
                command: Target::Open(i),
                status: if i == 1 {
                    Status::Disabled
                } else {
                    Status::Closed
                },
                active: false,
            })
            .collect();
        items.push(Item {
            id: String::new(),
            command: Target::Home,
            index: "插件中心".into(),
            ..items[0].clone()
        });
        items.push(Item {
            id: "settings".into(),
            command: Target::Open(15),
            index: "应用设置".into(),
            ..items[0].clone()
        });
        let mut prefs = Preferences::default();
        prefs.ensure_order(&items);
        let mut v = View::default();
        v.build(
            &items,
            &prefs,
            RECT {
                right: 208 * dpi / 96,
                bottom: 540 * dpi / 96,
                ..Default::default()
            },
            dpi,
        );
        (v, items, prefs)
    }
    #[test]
    fn hit_scroll_keyboard_and_fixed_rows() {
        for dpi in [96, 120, 144, 192] {
            let (mut v, items, _) = build(dpi);
            let x = v.u(24);
            let y = v.lines[2].y + v.lines[2].h / 2;
            assert!(v.hit(x, y) == Hit::Entry(0));
            assert!(v.hit(v.width - 1, y) == Hit::Resize);
            v.navigate(&items, 40);
            assert_eq!(v.cursor, Some(2));
            v.move_scroll(i32::MAX);
            assert_eq!(v.scroll, v.max);
            assert!(!v.move_scroll(1));
            assert!(v.hit(x, v.bottom + v.u(15)) == Hit::Entry(14));
            assert!(v.hit(x, v.height - v.u(20)) == Hit::Entry(15));
            v.navigate(&items, 36);
            assert_eq!(v.cursor, Some(0));
            assert_eq!(v.lines[2].y, v.top);
        }
    }
    #[test]
    fn drag_target_excludes_fixed_entries_and_search() {
        let (mut v, items, prefs) = build(96);
        v.press = Hit::Entry(15);
        assert!(!v.can_drag());
        v.press = Hit::Entry(2);
        assert!(v.can_drag());
        v.mouse = (20, v.top + 10);
        assert!(v.drop_slot().is_none());
        v.dragging = true;
        assert!(v.drop_slot().unwrap().0);
        v.mouse = (20, v.bottom);
        assert!(v.drop_slot().is_none());
        v.dragging = false;
        v.query = "nothing".into();
        v.cursor = None;
        v.build(
            &items,
            &prefs,
            RECT {
                right: 208,
                bottom: 540,
                ..Default::default()
            },
            96,
        );
        assert!(!v.can_drag());
        assert_eq!(v.cursor, None);
    }
    #[test]
    fn palette_prioritizes_recent_and_filters_disabled() {
        let (mut v, items, mut prefs) = build(96);
        prefs.remember("3");
        prefs.remember("1");
        v.popup = true;
        v.cursor = None;
        v.build(
            &items,
            &prefs,
            RECT {
                right: 540,
                bottom: 450,
                ..Default::default()
            },
            96,
        );
        assert_eq!(v.cursor, Some(3));
        assert!(!v.lines.iter().any(|l| l.entry == Some(1)));
        assert_eq!(v.lines[0].label, "最近使用");
    }
    #[test]
    fn update_badge_avoids_open_dot_and_hides_when_compact_or_popup() {
        for dpi in [96, 120, 144, 192] {
            let (mut v, items, _) = build(dpi);
            let settings = items.iter().find(|i| i.id == dj_native::SETTINGS).unwrap();
            let row = v
                .lines
                .iter()
                .find(|l| l.entry.is_some_and(|i| items[i].id == dj_native::SETTINGS))
                .unwrap();
            // Hidden when host_update is false.
            assert!(v.update_badge_rect(row.y, row.h, true).is_none());
            assert!(!v.entry_hint(settings).contains("发现主程序新版本"));

            v.host_update = true;
            // With Status::Open dot centered at width - u(24), dot left edge is width - u(24) - u(3).
            let dot_left = v.width - v.u(24) - v.u(3);
            let pill_open = v.update_badge_rect(row.y, row.h, true).unwrap();
            assert!(pill_open.right < dot_left);
            assert!(pill_open.left >= v.u(48));
            assert!(pill_open.top >= row.y && pill_open.bottom <= row.y + row.h);

            // Without status indicator, pill sits closer to the right edge.
            let pill_closed = v.update_badge_rect(row.y, row.h, false).unwrap();
            assert!(pill_closed.right > pill_open.right);
            assert!(pill_closed.right < v.width);

            // Hint includes update notice for settings only when not popup.
            let mut open_settings = settings.clone();
            open_settings.status = Status::Open;
            assert!(v.entry_hint(&open_settings).contains("发现主程序新版本"));
            assert!(v.entry_hint(&open_settings).contains("已打开"));
            assert!(!v.entry_hint(&items[0]).contains("发现主程序新版本"));

            // Compact rail returns None for the expanded pill.
            v.compact = true;
            assert!(v.update_badge_rect(row.y, row.h, true).is_none());
            assert!(v.entry_hint(settings).contains("发现主程序新版本"));

            // Popup palette hides both the pill and the hint suffix.
            v.compact = false;
            v.popup = true;
            assert!(v.update_badge_rect(row.y, row.h, true).is_none());
            assert!(!v.entry_hint(settings).contains("发现主程序新版本"));
        }
    }
}
