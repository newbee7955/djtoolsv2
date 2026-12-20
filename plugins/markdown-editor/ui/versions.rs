use super::*;
use fs::GitAction as G;
impl Desktop {
    pub(super) fn version_controls(&self, d: &fs::Document, cx: &mut Ctx) -> impl IntoElement {
        let path = d.path.clone();
        let mut bar = row().flex_wrap().gap_1();
        for (i, label) in [
            "本地快照",
            "创建里程碑",
            "Git 状态与历史",
            "对照 HEAD",
            "初始化 Git",
            "提交当前文件",
        ]
        .into_iter()
        .enumerate()
        {
            if d.read_only && i >= 4 {
                continue;
            }
            let path = path.clone();
            let version = d.version.clone();
            bar = bar.child(small(
                cx,
                format!("versions{i}"),
                label,
                false,
                move |s, _, cx| {
                    let path = path.clone();
                    let label = s.val("version-name", cx);
                    let request = match i {
                        0 => F::History { path },
                        1 => F::Milestone {
                            path,
                            label,
                            text: s.text(cx),
                        },
                        2 => F::Repository {
                            path,
                            action: G::Status,
                        },
                        3 => F::Git { path },
                        4 => {
                            s.confirm(
                                "在当前工作区根目录初始化本地 Git 仓库？",
                                cx,
                                move |s, _, cx| {
                                    s.history(
                                        F::Repository {
                                            path,
                                            action: G::Init,
                                        },
                                        cx,
                                    )
                                },
                            );
                            return;
                        }
                        _ => {
                            if s.desk.dirty {
                                s.alert("请先保存修改再提交", cx);
                                return;
                            }
                            let version = version.clone();
                            s.confirm(
                                format!("以 Doujiao <doujiao@localhost> 提交 {path}？"),
                                cx,
                                move |s, _, cx| {
                                    s.history(
                                        F::Repository {
                                            path,
                                            action: G::Commit {
                                                message: label,
                                                version,
                                            },
                                        },
                                        cx,
                                    )
                                },
                            );
                            return;
                        }
                    };
                    s.history(request, cx)
                },
            ));
        }
        let mut list = col()
            .id("history")
            .overflow_y_scrollbar()
            .max_h(px(240.))
            .gap_1()
            .child(self.field("version-name"))
            .child(bar);
        if self.desk.history.is_empty() {
            list = list.child(hint("暂无版本记录。可命名当前正文，或提交已保存的文件。"))
        }
        for (i, h) in self.desk.history.iter().enumerate() {
            let git = h.id.len() == 40;
            let suffix = if git {
                format!("Git {}", &h.id[..8])
            } else {
                format!("{} B", h.size)
            };
            let mut item = row().flex_wrap().child(hint(format!(
                "{} · {} · {}",
                date(h.created as i64 / 1000),
                short(&h.label, 24),
                suffix
            )));
            for (k, label) in ["比较", "复制", "恢复", "删除"].into_iter().enumerate() {
                if (git && k == 3) || (d.read_only && k == 2) {
                    continue;
                }
                let path = path.clone();
                let id = h.id.clone();
                let version = d.version.clone();
                item = item.child(small(
                    cx,
                    format!("revision-{i}-{k}"),
                    label,
                    false,
                    move |s, _, cx| {
                        let (path, id, version) = (path.clone(), id.clone(), version.clone());
                        if k == 2 && s.desk.dirty {
                            s.alert("请先保存未写入的修改", cx);
                            return;
                        }
                        let op = match (git, k) {
                            (true, 0) => F::Repository {
                                path,
                                action: G::Compare { id },
                            },
                            (true, 1) => F::Repository {
                                path,
                                action: G::Copy { id },
                            },
                            (true, 2) => F::Repository {
                                path,
                                action: G::Restore { id, version },
                            },
                            (_, 0) => F::Diff { path, id },
                            (_, 1) => F::CopySnapshot { path, id },
                            (_, 2) => F::Revert { path, id, version },
                            _ => F::DeleteSnapshot { path, id },
                        };
                        match k {
                            2 => s.confirm(
                                "恢复此版本并替换当前磁盘文件？原内容将保留为快照。",
                                cx,
                                move |s, _, cx| s.request(Op::Files(op), None, cx),
                            ),
                            3 => s.confirm(
                                "永久删除这条本地快照？",
                                cx,
                                move |s, _, cx| s.history(op, cx),
                            ),
                            _ => s.history(op, cx),
                        }
                    },
                ))
            }
            list = list.child(item)
        }
        list
    }
}

use gpui::component::scroll::ScrollableElement as _;
