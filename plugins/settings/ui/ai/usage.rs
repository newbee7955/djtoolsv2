use super::*;

fn scene_name(scene: &str) -> &str {
    match scene {
        "test-chat" => "对话测试",
        "test-vision" => "图片测试",
        "test-embedding" => "向量测试",
        "embedding" => "向量计算",
        _ => api::SCENES
            .iter()
            .find(|(s, _)| *s == scene)
            .map(|(_, n)| *n)
            .unwrap_or("其他"),
    }
}
impl Desktop {
    pub(super) fn ai_usage(&self, cx: &mut Ctx) -> Div {
        let ai = &self.desk.ai;
        let calls = &ai.usage;
        let mut header = row()
            .child(heading("最近 200 次调用"))
            .child(div().flex_1());
        if !calls.is_empty() {
            header = header.child(small(
                cx,
                "usage-remove",
                "清空记录",
                false,
                |s, _, cx| {
                    s.confirm(
                        "确定清空本机的 AI 调用记录与用量统计？",
                        cx,
                        |s, _, cx| s.send_ai(Action::ClearUsage, cx),
                    )
                },
            ));
        }
        let mut stats = row().flex_wrap();
        let ok = calls.iter().filter(|u| u.error.is_empty()).count();
        let input = calls.iter().map(|u| u.input as u128).sum::<u128>();
        let output = calls.iter().map(|u| u.output as u128).sum::<u128>();
        let total = calls.iter().map(|u| u.total as u128).sum::<u128>();
        for (name, n) in [
            ("成功 / 调用", format!("{ok} / {}", calls.len())),
            ("输入 Token", input.to_string()),
            ("输出 Token", output.to_string()),
            ("总 Token", total.to_string()),
        ] {
            stats = stats.child(col().flex_1().gap_1().child(hint(name)).child(heading(n)));
        }
        let mut body=card().gap_3().flex_none().child(header).child(stats)
            .child(hint("仅统计服务返回的 Token 数。保留时间、场景、模型、耗时、结果和用量，不记录问答正文或密钥。"));
        if calls.is_empty() {
            return body.child(label("暂时没有调用记录"));
        }
        let loaded = self.desk.ai_panel.history_limit.min(calls.len());
        let generation = self.desk.ai_panel.generation;
        for log in calls.iter().take(loaded) {
            let provider = match log.provider.as_str() {
                "onnx" => "ONNX",
                "ollama" => "Ollama",
                _ => ai
                    .provider(&log.provider)
                    .map(|p| p.name.as_str())
                    .unwrap_or("已移除的配置"),
            };
            let status = if log.error.is_empty() {
                badge("成功")
            } else {
                hint(log.error.clone()).text_color(rgb(kit::tokens().danger))
            };
            body = body.child(
                col()
                    .flex_none()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(kit::tokens().border))
                    .child(
                        row()
                            .flex_wrap()
                            .child(hint(date(log.time)))
                            .child(
                                div()
                                    .text_size(kit::font(0.))
                                    .child(scene_name(&log.scene).to_owned()),
                            )
                            .child(hint(format!(
                                "{} · {}",
                                short(provider, 14),
                                short(&log.model, 27)
                            )))
                            .child(div().flex_1())
                            .child(status),
                    )
                    .child(hint(format!(
                        "{} ms    输入 {}    输出 {}    合计 {} Token",
                        log.latency_ms, log.input, log.output, log.total
                    ))),
            );
        }
        body.child(kit::more(
            cx,
            "log-end",
            loaded,
            Some(calls.len()),
            self.busy,
            false,
            move |s, _, cx| {
                let p = &mut s.desk.ai_panel;
                if p.tab == 3 && p.generation == generation && p.history_limit == loaded {
                    p.history_limit += 20;
                    cx.notify()
                }
            },
        ))
    }
}
