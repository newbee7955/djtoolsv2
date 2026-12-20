# 剪贴板历史记录 · CL

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [clipboard-history 1.2.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/manifest.json)。随宿主内置 1.2.1。声明的能力包括 `clipboard.history`、`knowledge.base.ingest`。

2.0 已接入[独立插件](../../plugins/clipboard-history/app.json)、[原生窗口](../../plugins/clipboard-history/ui/mod.rs)和[控制器](../../plugins/clipboard-history/service/mod.rs)。

记录是否开启和数据保留期归剪贴板插件所有。与需要单独授权的 MCP 系统历史工具分开。

**共 12 项**　有对应实现 12　部分对应 0　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| CL-001 | 记录开关与系统剪贴板监听 | 有对应实现 | 默认关闭。确认开启才监听 Windows 的后续复制事件，不导入 Win + V 的历史。关窗后可在后台继续记录 | 开关切换后验证仅记录开启后的项目 | [旧A·40](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L40) [旧A·341](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L341) [新](../../plugins/clipboard-history/service/windows.rs) |
| CL-002 | 暂停 15 分钟、1 小时与立即恢复 | 有对应实现 | 暂停时注销监听，到期由后台计时器恢复。恢复不补抓暂停期间的内容 | 暂停期间复制无新记录，恢复后可采集 | [旧A·192](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L192) [旧A·344](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L344) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-003 | 未置顶保留期和数量上限 | 有对应实现 | 可选不限、1、7、30 或 90 天及 1 到 2000 条。置顶项独立保留 | 比较跨天及超量样本，验证不限天数与置顶例外 | [旧A·345](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L345) [旧H·268](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/clipboard-history.ts#L268) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-004 | 排除应用与偏好持久化 | 有对应实现 | 按来源及前台程序名过滤，保存在当前 Windows 用户保护的本地索引中 | 设置排除项再重启，核对偏好和来源过滤 | [旧H·282](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/clipboard-history.ts#L282) [旧A·186](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L186) [新](../../plugins/clipboard-history/service/windows.rs) |
| CL-005 | 文字和图片记录、持久化预览 | 有对应实现 | 文字上限 1 MiB，PNG 上限 4 MiB。识别位图并转 PNG，正文、原图与索引由 DPAPI 分别保护 | 重开后核对文字、缩略图与原图 | [旧H·312](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/clipboard-history.ts#L312) [旧A·536](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L536) [新](../../plugins/clipboard-history/service/windows.rs) |
| CL-006 | 窗口聚焦、列表刷新及手动刷新 | 有对应实现 | 收到变更通知或激活窗口会刷新。查看详情时保留当前记录，也可手工刷新 | 在其他应用复制后返回，内容更新且无重复 | [旧A·76](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L76) [旧A·92](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L92) [新](../../plugins/clipboard-history/ui/mod.rs) |
| CL-007 | 关键词检索与类型过滤 | 有对应实现 | 全文、来源、文字、图片和置顶筛选，每页 24 条 | 混合文本图片和置顶记录，切换筛选再清空 | [旧A·330](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L330) [旧A·425](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L425) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-008 | 详情浮窗与完整内容查看 | 有对应实现 | 单独读取选中项的完整文本或图片，显示在窗口内的浮层 | 打开长文本和图片详情，核对关闭后选中项 | [旧A·198](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L198) [旧A·557](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L557) [新](../../plugins/clipboard-history/ui/mod.rs) |
| CL-009 | 一键回写文本和图片 | 有对应实现 | 向系统剪贴板写回文字或图像，重复内容去重 | 分别粘贴到测试接收端，比对类型与内容 | [旧A·104](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L104) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-010 | 历史记录收录到知识库 | 有对应实现 | 通过受保护的本地请求转到知识库收录，应用知识库自身的敏感内容及审核规则 | 分别发送文本和图片，核对来源与隐私 | [旧A·133](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L133) [旧A·158](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L158) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-011 | 置顶与取消置顶 | 有对应实现 | 置顶项排在前面。取消置顶后重新参与到期和数量清理 | 置顶后重开，取消后可被批量清理 | [旧A·209](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L209) [旧H·353](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/clipboard-history.ts#L353) [新](../../plugins/clipboard-history/service/mod.rs) |
| CL-012 | 删除单条与清空未置顶记录 | 有对应实现 | 逐项删除或确认清空未置顶记录，联动清理对应加密内容文件 | 有置顶项时执行两种删除，确认保留范围 | [旧A·226](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L226) [旧A·245](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx#L245) [新](../../plugins/clipboard-history/service/mod.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/clipboard-history/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/src/App.tsx) |
| 旧H | [apps/host/src/main/services/clipboard-history.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/clipboard-history.ts) |
