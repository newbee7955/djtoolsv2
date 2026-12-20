use super::*;
use dj_studio::downloader::{Op as DlOp, Platform, TaskStatus};

impl Desktop {
    pub(super) fn dl_progress_panel(&self, cx: &mut Ctx) -> Div {
        let tasks = &self.desk.dl.tasks;
        let active_count = tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    TaskStatus::Pending | TaskStatus::Downloading | TaskStatus::Merging
                )
            })
            .count();

        let mut list = col()
            .id("dl-tasks-scroll")
            .max_h(px(220.))
            .overflow_y_scrollbar()
            .gap_2();

        let loaded = self.desk.dl_panel.task_limit.min(tasks.len());
        for (idx, t) in tasks.iter().take(loaded).enumerate() {
            let (status_label, status_color) = match t.status {
                TaskStatus::Pending => ("排队中", kit::tokens().accent),
                TaskStatus::Downloading => ("下载中", kit::tokens().accent),
                TaskStatus::Merging => ("FFmpeg 混流中", kit::tokens().warning),
                TaskStatus::Completed => ("已完成", kit::tokens().accent),
                TaskStatus::Failed => ("下载失败", kit::tokens().danger),
                TaskStatus::Cancelled => ("已取消", kit::tokens().muted),
            };
            let plat = match t.platform {
                Platform::Douyin => "抖音",
                Platform::Bilibili => "B站",
            };
            let task_id = t.task_id.clone();
            let pct = t.progress.min(100) as f32 / 100.0;
            let bar_color = match t.status {
                TaskStatus::Failed => kit::tokens().danger,
                TaskStatus::Completed => kit::tokens().accent,
                TaskStatus::Merging => kit::tokens().warning,
                _ => kit::tokens().accent,
            };

            let mut item = col()
                .flex_none()
                .p_3()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(kit::tokens().border))
                .bg(gpui::rgb(kit::tokens().panel))
                .gap_2()
                .child(
                    row()
                        .gap_2()
                        .child(badge(plat))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::MEDIUM)
                                .line_clamp(1)
                                .child(t.filename.clone()),
                        )
                        .child(
                            hint(format!("{} · {}% · {}", status_label, t.progress, t.speed))
                                .text_color(gpui::rgb(status_color)),
                        )
                        .when(
                            matches!(
                                t.status,
                                TaskStatus::Pending | TaskStatus::Downloading | TaskStatus::Merging
                            ),
                            |d| {
                                let tid = task_id.clone();
                                d.child(small(
                                    cx,
                                    format!("dl-cancel-{idx}"),
                                    "取消",
                                    false,
                                    move |s, _, cx| {
                                        s.dl_dispatch(
                                            DlOp::CancelTask {
                                                task_id: tid.clone(),
                                            },
                                            cx,
                                        );
                                    },
                                ))
                            },
                        )
                        .when(
                            matches!(t.status, TaskStatus::Failed | TaskStatus::Cancelled),
                            |d| {
                                let tid = task_id.clone();
                                d.child(small(
                                    cx,
                                    format!("dl-retry-{idx}"),
                                    "重试",
                                    false,
                                    move |s, _, cx| {
                                        s.dl_dispatch(
                                            DlOp::RetryTask {
                                                task_id: tid.clone(),
                                            },
                                            cx,
                                        );
                                    },
                                ))
                            },
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(gpui::rgb(kit::tokens().border))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(if t.status == TaskStatus::Failed {
                                    1.0
                                } else {
                                    pct
                                }))
                                .bg(gpui::rgb(bar_color)),
                        ),
                );

            if let Some(err) = t.error.as_ref().filter(|e| !e.is_empty()) {
                item = item.child(
                    div()
                        .p_2()
                        .rounded(kit::radius())
                        .bg(gpui::rgb(kit::warning_bg()))
                        .text_size(kit::font(-2.))
                        .text_color(gpui::rgb(kit::tokens().danger))
                        .child(format!("失败原因: {err}")),
                );
            }
            list = list.child(item);
        }

        list = list.child(kit::more(
            cx,
            "dl-task-end",
            loaded,
            Some(tasks.len()),
            self.busy,
            false,
            move |s, _, cx| {
                if s.desk.dl_panel.task_limit == loaded && s.desk.dl.tasks.len() > loaded {
                    s.desk.dl_panel.task_limit += 12;
                    cx.notify()
                }
            },
        ));
        col()
            .flex_none()
            .border_t_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .bg(gpui::rgb(kit::tokens().sidebar))
            .p_4()
            .gap_3()
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                        "下载任务监控（共 {} 项 · 进行中 {} 项）",
                        tasks.len(),
                        active_count
                    )))
                    .child(div().flex_1())
                    .child(small(
                        cx,
                        "dl-clear-done",
                        "清除已完成",
                        false,
                        |s, _, cx| {
                            s.dl_dispatch(
                                DlOp::ClearTasks {
                                    only_finished: true,
                                },
                                cx,
                            );
                        },
                    ))
                    .child(small(
                        cx,
                        "dl-clear-all",
                        "清空列表",
                        false,
                        |s, _, cx| {
                            s.dl_dispatch(
                                DlOp::ClearTasks {
                                    only_finished: false,
                                },
                                cx,
                            );
                        },
                    )),
            )
            .child(list)
    }
}

use gpui::component::scroll::ScrollableElement as _;
