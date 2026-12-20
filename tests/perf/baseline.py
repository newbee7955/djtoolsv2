"""Apply the paired frame timer to a disposable Preview 5 source tree."""

from pathlib import Path
import sys

base = Path(sys.argv[1])


def patch(path, a, b):
    p = base / path
    s = p.read_text(encoding="utf-8")
    assert s.count(a) == 1, (path, a)
    p.write_text(s.replace(a, b), encoding="utf-8")


main = "plugins/runtime-window/src/main.rs"
patch(
    main,
    "mod dialog;",
    """mod dialog;
mod timing;
impl Desktop {
    fn measure_ready(&self)->bool {
        #[cfg(feature="files")]
        return self.test_ready();
        #[cfg(feature="tools")]
        return self.status.active;
    }
    fn measure_event(&mut self,index:usize,w:&mut Window,cx:&mut Context<Self>){
        #[cfg(feature="tools")]
        self.select((index+1)%2,w,cx);
        #[cfg(feature="files")]
        self.test_refresh(cx);
    }
}
""",
)
(base / "plugins/runtime-window/src/timing.rs").write_bytes(
    (Path(__file__).with_name("frame.rs")).read_bytes()
)
for p in ["plugins/runtime-window/src/view.rs", "plugins/dev-toys/ui/mod.rs"]:
    patch(
        p,
        "fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {",
        "fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {\n        self.measure(window,cx);",
    )
patch(
    "plugins/file-workspace/ui/mod.rs",
    "impl Desktop {",
    """impl Desktop {
    pub(crate) fn test_ready(&self)->bool{self.desk.started && self.desk.files.entries.len()==120}
    pub(crate) fn test_refresh(&mut self,cx:&mut Ctx){self.browse(String::new(),cx)}
""",
)

patch(
    "plugins/dev-toys/ui/actions.rs", "pub(super) fn select(", "pub(crate) fn select("
)
