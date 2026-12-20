# 屏幕贴图标注 · PIN

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 2026-12-18 · 1.x 1.7.3 → 2.0 Preview 9

1.x 源码取自 [screen-pin 1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/manifest.json)。随宿主内置 1.1.0。声明的能力包括 `screen.pin`、`clipboard.history`、`screen.capture`、`knowledge.base.ingest`。

2.0 未找到对应的独立插件。核对依据为 [发行目标](../../build.ps1) 和 [随包清单](README.md#发行范围)。表内“未迁移”指从该插件入口无法完成此流程。

贴图工作台、独立悬浮窗和知识库联动都需要单独入口。普通插件弹窗不等于屏幕贴图。

**共 19 项**　未迁移 19

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 工作台和活动贴图

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| PIN-001 | 从剪贴板图片和图片文件创建贴图 | 未迁移 | 无本插件入口 | 按钮和快捷键分别核对无图、有效图片 | [旧A·49](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L49) [旧A·61](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L61) |
| PIN-002 | 拖放图片生成独立贴图 | 未迁移 | 无本插件入口 | 多文件输入核对数量与无效项 | [旧A·130](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L130) [旧A·254](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L254) |
| PIN-003 | 划选截屏创建贴图 | 未迁移 | 无本插件入口 | 取消不新增窗口，完成后贴图在选区位置 | [旧A·162](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L162) [旧A·286](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L286) |
| PIN-004 | 活动贴图列表及透明度、穿透状态 | 未迁移 | 无本插件入口 | 多贴图操作后核对对应项 | [旧A·363](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L363) [旧A·411](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L411) |
| PIN-005 | 单张穿透开关与全部取消穿透 | 未迁移 | 无本插件入口 | 恢复后每张可拖动 | [旧A·181](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L181) [旧A·171](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L171) |
| PIN-006 | 关闭全部、历史快照与重新钉图 | 未迁移 | 无本插件入口 | 从历史恢复指定项目 | [旧A·188](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L188) [旧A·196](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L196) |

## 浮窗交互

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| PIN-007 | 原始分辨率展示与拖动置顶窗口 | 未迁移 | 无本插件入口 | 缩放后跨屏拖动检查边界 | [旧F·81](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L81) [旧F·105](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L105) |
| PIN-008 | 滚轮缩放与复原 100% | 未迁移 | 无本插件入口 | 核对缩放比例及复位坐标 | [旧F·144](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L144) [旧F·925](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L925) |
| PIN-009 | 透明度连续调节和快捷档位 | 未迁移 | 无本插件入口 | 调整一幅图时其他贴图不变 | [旧F·144](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L144) [旧F·949](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L949) |
| PIN-010 | 鼠标穿透、悬停控制条与退出 | 未迁移 | 无本插件入口 | 穿透时下层可点击并可恢复 | [旧F·170](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L170) [旧F·840](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L840) |
| PIN-011 | 双击或空格标注、键盘取消与关闭 | 未迁移 | 无本插件入口 | 区分退出绘制与关闭贴图 | [旧F·185](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L185) [旧F·504](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L504) |
| PIN-012 | 画笔与荧光笔 | 未迁移 | 无本插件入口 | 缩放后笔迹对齐且透明度正确 | [旧F·637](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L637) [旧F·644](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L644) |
| PIN-013 | 矩形、椭圆、箭头和直线 | 未迁移 | 无本插件入口 | 不同方向拖动绘制 | [旧F·651](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L651) [旧F·669](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L669) |
| PIN-014 | 递增序号与内联文字 | 未迁移 | 无本插件入口 | 多次落点后检查编号与中文输入 | [旧F·687](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L687) [旧F·386](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L386) |
| PIN-015 | 马赛克、颜色和粗细 | 未迁移 | 无本插件入口 | 切换工具后验证打码与样式 | [旧F·701](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L701) [旧F·725](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L725) |
| PIN-016 | 撤销、清空和完成标注 | 未迁移 | 无本插件入口 | 原图不被清空 | [旧F·412](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L412) [旧F·429](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L429) |
| PIN-017 | 复制和另存带标注的合成图 | 未迁移 | 无本插件入口 | 核对输出尺寸、缩放与图层 | [旧F·459](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L459) [旧F·467](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L467) |
| PIN-018 | 右键菜单与工作台快捷动作 | 未迁移 | 无本插件入口 | 通过两个入口操作同一张贴图 | [旧F·879](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L879) [旧A·455](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L455) |
| PIN-019 | 工作台与浮窗收录到知识库 | 未迁移 | 无本插件入口 | 核对选中的图片、来源与取消反馈 | [旧A·210](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx#L210) [旧F·474](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx#L474) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/screen-pin/src/components/PinWorkbenchView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinWorkbenchView.tsx) |
| 旧F | [plugins/screen-pin/src/components/PinFloatingView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/src/components/PinFloatingView.tsx) |
