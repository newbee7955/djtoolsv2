# 轻量图片编辑 · IM

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [image-editor 1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/manifest.json)。不在随包内置清单中。声明的能力包括 `workspace`、`clipboard.history`、`screen.capture`。

2.0 新增 [原生界面](../../plugins/image-editor/ui/mod.rs)、[画布交互](../../plugins/image-editor/ui/surface.rs)、[截图](../../plugins/image-editor/ui/capture.rs)、[控制器](../../plugins/image-editor/service/mod.rs)、[绘制](../../plugins/image-editor/service/draw.rs)和[合成数据用例](../../plugins/image-editor/service/tests.rs)。

工具栏用公共图标按钮，区分主操作、选择和禁用。截图测试见 [合成画面实测](../../tests/perf/snipping12.py)。截图与编辑后的图像输出属于图片编辑器。知识库截图收录只覆盖图像入口。

**共 21 项**　有对应实现 20　部分对应 1　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。表中源码行保留 1.x 对照，2.0 入口见上方。

## 画布和图片来源

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| IM-001 | 打开本地图片与拖放导入 | 有对应实现 | 文件选择和单图拖入，有图时确认替换，解码失败保留原图 | 检查覆盖提示、尺寸和无效文件 | [旧A·131](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L131) [旧A·834](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L834) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-002 | 创建空白 1080p 画布 | 有对应实现 | 新建 1920 × 1080 白底画布并清空历史 | 核对新建大小及再次新建清空范围 | [旧A·145](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L145) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-003 | 划选截图、全屏直截 | 有对应实现 | [选区内标注](../../plugins/image-editor/ui/snip.rs) 支持矩形、箭头、画笔、文字、马赛克、撤销与重做。空格全选当前显示器，可直接复制、另存、贴图或完成并导入 | 核对导出边界、中文、打码与取消，跨屏缩放需实机验证 | [旧A·621](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L621) [旧T·275](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx#L275) [新](../../plugins/image-editor/ui/capture.rs) |
| IM-004 | 宿主全局截图与窗口内按键 | 部分对应 | 豆角内 Alt + A 或 Ctrl + Shift + A 跨标签按需调起，仅选择完成后回到原编辑器，覆盖画布前确认。豆角外仅在编辑器打开且用户启用时注册 Ctrl + Shift + A，关闭后释放 | 热键触发一次，失焦后按预期处理 | [旧A·642](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L642) [旧A·721](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L721) [新](../../plugins/image-editor/ui/capture.rs) |
| IM-005 | 剪贴板粘贴图片 | 有对应实现 | 仅手动粘贴图片，编码后文件限 8 MiB | 区分普通文本和图像，粘贴后可继续标注 | [旧A·659](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L659) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-006 | 缩放、原始比例、自适应和平移 | 有对应实现 | 原大、适应、指针中心滚轮缩放，空格或平移工具拖动，预览最长边 1440 | 缩放后鼠标指向与标注坐标一致 | [旧A·80](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L80) [旧A·772](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L772) [新](../../plugins/image-editor/ui/mod.rs) |

## 标注与变换

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| IM-007 | 矩形、圆形和填充 | 有对应实现 | 矩形、椭圆，切换描边和填充 | 分别切换描边和填充，核对导出 | [旧R·67](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L67) [旧R·98](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L98) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-008 | 箭头与直线 | 有对应实现 | 双向拖动，箭头指向释放端 | 反方向拖动后核对端点与箭头 | [旧R·19](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L19) [旧R·122](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L122) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-009 | 自由画笔与荧光笔 | 有对应实现 | 连续笔画，荧光笔半透明合成 | 连续笔画及透明叠色正确 | [旧R·139](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L139) [旧R·170](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L170) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-010 | 序号标记与重新编号 | 有对应实现 | 点击放置，重置后从 1 开始 | 连续标记、重置后观察下一个编号 | [旧R·195](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L195) [旧T·610](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx#L610) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-011 | 文字输入与字号 | 有对应实现 | 先输入多行文字，点击画布放置，Esc 退出。系统字体绘制 | 中文、多行与取消输入正确 | [旧R·229](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L229) [旧A·421](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L421) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-012 | 区域马赛克与涂抹打码 | 有对应实现 | 区域和涂抹打码，按粒度分块平均 | 不同粒度的结果在导出时保持 | [旧R·274](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L274) [旧R·332](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts#L332) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-013 | 颜色和线宽设置 | 有对应实现 | 预设色板和尺寸档位 | 修改后新标注使用新样式 | [旧T·542](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx#L542) [旧T·561](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx#L561) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-014 | 比例裁剪及确认、取消 | 有对应实现 | 自由及五种比例，拖动四角，确认或取消 | 拖动控制点，核对画布与标注变换 | [旧C·43](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/CropOverlay.tsx#L43) [旧T·508](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx#L508) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-015 | 顺时针旋转与水平翻转 | 有对应实现 | 底图和合成图同步变换 | 检查叠加图层跟随变换 | [旧A·475](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L475) [旧A·499](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L499) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-016 | 撤销、重做与快捷键 | 有对应实现 | Ctrl Z、Ctrl Shift Z 或 Ctrl Y，历史最多 40 步，按 256 MiB 预算缩短 | 连续绘制后按栈回退和重做 | [旧A·179](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L179) [旧A·186](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L186) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-017 | 清空标注与清空画布 | 有对应实现 | 清空标注可撤销，清空画布需要确认 | 前者保留底图，后者返回空状态 | [旧A·193](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L193) [旧A·201](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L201) [新](../../plugins/image-editor/ui/mod.rs) |

## 输出

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| IM-018 | 复制合成图片 | 有对应实现 | 复制合成图至 Windows DIB | 在测试接收端粘贴，核对图层合并 | [旧A·529](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L529) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-019 | 工作目录保存与另存文件 | 有对应实现 | 图库 PNG，另存 PNG 或 JPG 新文件，JPG 白底 | 检验实际文件编码、透明度和取消路径 | [旧A·564](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L564) [旧A·595](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx#L595) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-020 | 工作区图库、重开及定位 | 有对应实现 | 图库滚动时按批追加缩略图，重开已合并的 PNG 和资源管理器定位 | 从图库找回产物并定位文件 | [旧W·21](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/WorkspaceDrawer.tsx#L21) [旧W·49](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/WorkspaceDrawer.tsx#L49) [新](../../plugins/image-editor/ui/mod.rs) |
| IM-021 | 图库单删与批量清空 | 有对应实现 | 确认后删除单图或本次列出的全部图库文件 | 核对确认及取消后残留文件 | [旧W·62](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/WorkspaceDrawer.tsx#L62) [旧W·75](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/WorkspaceDrawer.tsx#L75) [新](../../plugins/image-editor/ui/mod.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/image-editor/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/App.tsx) |
| 旧C | [plugins/image-editor/src/components/CropOverlay.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/CropOverlay.tsx) |
| 旧R | [plugins/image-editor/src/lib/canvas-renderer.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/lib/canvas-renderer.ts) |
| 旧T | [plugins/image-editor/src/components/Toolbar.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/Toolbar.tsx) |
| 旧W | [plugins/image-editor/src/components/WorkspaceDrawer.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/src/components/WorkspaceDrawer.tsx) |
