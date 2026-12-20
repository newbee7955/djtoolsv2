//! Only in the performance build. Run the actual API 2 renderer over fixed,
//! in-memory screen data. No plugin code or native view DLLs run in this probe.
use super::*;
pub fn requested() -> Option<String> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1)?.as_str() == "--batch"
        && args.get(2)?.as_str() == "--profile"
        && args.get(3)?.starts_with("perf-")
        && args.get(4)?.as_str() == "--surface-pair-test"
        && matches!(args.get(5)?.as_str(), "a" | "b" | "ab")
    {
        Some(args[5].clone())
    } else {
        None
    }
}
pub fn run(mode: String) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            for id in mode.chars() {
                let screen = Screen {
                    title: format!("paired-ui-{id}"),
                    heading: format!("测试列表 {id}"),
                    search: true,
                    rows: (0..200)
                        .map(|idx| dj_surface::Entry {
                            id: format!("{id}-{idx}"),
                            label: format!("合成文档 {id}-{idx:03}.md"),
                            detail: "本地工作区".into(),
                            badge: "文本".into(),
                            meta: "256 KB".into(),
                            actions: vec![dj_surface::btn("options", "操作")],
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1120.), px(715.)),
                        cx,
                    ))),
                    focus: false,
                    show: true,
                    ..Default::default()
                };
                let (tx, events) = mpsc::channel();
                let (inbox, rx) = async_channel::bounded(6);
                std::thread::spawn(move || {
                    while events.recv().is_ok() {}
                    drop(inbox)
                });
                let task = gpui_kit::open_window(options, cx, move |w, cx| {
                    cx.new(move |cx| Desktop::new(w, cx, Box::new(screen), 1, tx, rx))
                });
                cx.spawn(async move |cx| {
                    if task.await.is_err() {
                        cx.update(|cx| cx.quit());
                    }
                })
                .detach();
            }
        });
}
