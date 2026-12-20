# 音视频转换 · MC

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 2026-12-18 · 1.x 1.7.3 → 2.0 Preview 9

1.x 源码取自 [media-converter 1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/manifest.json)。不在随包内置清单中。声明的能力包括 `media.convert`、`workspace`。

2.0 未找到对应的独立插件。核对依据为 [发行目标](../../build.ps1) 和 [随包清单](README.md#发行范围)。表内“未迁移”指从该插件入口无法完成此流程。

应用设置中的 FFmpeg 配置只解决组件可用性。旧插件还包含参数、队列、进度、取消与结果操作。

**共 13 项**　未迁移 13

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| MC-001 | FFmpeg 依赖探测与缺失提示 | 未迁移 | 无本插件入口 | 只有组件可用后才开始转码 | [旧A·83](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L83) [旧A·295](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L295) |
| MC-002 | 选择、拖入媒体与探测元数据 | 未迁移 | 无本插件入口 | 混合有效和无效媒体，核对时长及大小 | [旧A·92](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L92) [旧H·209](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/ipc/bridge.ts#L209) |
| MC-003 | 视频格式与画质预设 | 未迁移 | 无本插件入口 | 检查实际输出容器与编码参数 | [旧A·315](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L315) [旧A·339](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L339) |
| MC-004 | 视频缩放与帧率 | 未迁移 | 无本插件入口 | 分别保持原值与指定目标，核对结果 | [旧A·355](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L355) [旧A·369](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L369) |
| MC-005 | 音频提取和格式、码率转换 | 未迁移 | 无本插件入口 | 检查音轨、时长和目标格式 | [旧A·384](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L384) [旧A·407](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L407) |
| MC-006 | GIF 帧率、宽度、起点和长度 | 未迁移 | 无本插件入口 | 核对输出帧、尺寸和截取时间 | [旧A·422](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L422) [旧A·454](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L454) |
| MC-007 | 起点、时长与流复制快剪 | 未迁移 | 无本插件入口 | 核对起止边界和无损模式 | [旧A·478](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L478) [旧A·508](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L508) |
| MC-008 | 轻度、推荐和极限压缩 | 未迁移 | 无本插件入口 | 各档输出均可播放，记录大小变化 | [旧A·513](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L513) [旧A·520](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L520) |
| MC-009 | 参数随新增任务保存、单个执行 | 未迁移 | 无本插件入口 | 修改选项后比较新旧任务 | [旧A·169](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L169) [旧A·312](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L312) |
| MC-010 | 批量启动队列 | 未迁移 | 无本插件入口 | 部分失败时其他任务仍能完成 | [旧A·197](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L197) [旧A·588](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L588) |
| MC-011 | 取消转码与移除任务 | 未迁移 | 无本插件入口 | 取消运行中任务，再移除已完成项 | [旧A·207](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L207) [旧H·229](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/ipc/bridge.ts#L229) |
| MC-012 | 进度、状态、结果大小 | 未迁移 | 无本插件入口 | 核对进度、失败说明和最终文件 | [旧A·670](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L670) [旧A·690](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L690) |
| MC-013 | 打开输出及资源管理器定位 | 未迁移 | 无本插件入口 | 两个入口均对应正确产物 | [旧A·220](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L220) [旧A·224](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx#L224) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/media-converter/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/src/App.tsx) |
| 旧H | [apps/host/src/main/ipc/bridge.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/ipc/bridge.ts) |
