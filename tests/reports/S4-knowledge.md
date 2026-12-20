# 豆角 2.0 Preview 4 知识库逐项核对

核对基准为 2026-12-18 本机 1.x 工作区的源码，包括未提交内容。核对范围覆盖原生窗口中的七组 1.x 操作、收录卡片与桌面入口、核心服务、模型、同步与配置备份。原生版本增加「收录与审核」页，AI 问答仍在知识库内，问答、视觉和向量模型均在全局 AI 服务配置。本页记录 Preview 4 的验收过程。Preview 5 已完成独立插件集成，文中源码链接已指向新位置。当前操作及测试结论见 [Preview 5](S5.md)。

## Preview 4 的验收步骤

1. 解压到独立目录，先退出旧的 **2.0** 托盘进程。1.x 可继续运行。启动 dj-core.exe，首次进入知识库按提示安装本地插件。已有 2.0 配置请在插件中心检查知识库 2.0.1。
2. 打开 **知识库 → 知识库设置 → 开启右键收录**。在资源管理器中对单个文件、多选文件、文件夹及目录空白处分别检查菜单。在 Windows 11 可查看「显示更多选项」。进入预览后可只选新增项，或改为归档副本。
3. 导入两篇无敏感信息的测试文档。待审数应增加两篇。撤销其中一篇，发布另一篇。被撤销的应进回收站，已发布的可检索并能在本地问答打开引用。再暂停已发布版本，旧引用与使用该资料的追问应失效。
4. 检查 **资料管理 → 空间与模板**、**时间线** 和 **数据来源 → 检查本地来源**。复制一份样本并移动位置，用按内容校验的映射预览修复引用。不要拿生产目录做移动测试。
5. 在关闭右键开关后复查三种菜单均消失，退出托盘。右键开关默认关闭，变更仅针对注册它的 2.0 配置。程序换目录前先关闭菜单。

## 功能与证据

| 功能 | 2.0 代码和检查 |
| --- | --- |
| 文件、目录、剪贴板、截图、历史、快捷键、切库 | [收录核心](../../plugins/knowledge-base/service/capture/mod.rs)、[目录扫描](../../plugins/knowledge-base/service/capture/scan.rs)、[存储](../../plugins/knowledge-base/service/capture/storage.rs)、[原生窗口](../../plugins/knowledge-base/ui/capture.rs)、[注册与传参](../../plugins/runtime-service/src/shell.rs)。[收录回归](../../plugins/knowledge-base/service/capture/tests.rs) 和 [打包内自检](../../plugins/knowledge-base/service/smoke.rs) 检查重复、篡改、撤销、隔离和权限。 |
| 分类与模板、冲突与关系、批量整理、AI 补处理、时间线 | [资料和时间线逐项核对](S4-records.md) 和 [SQLite 集成测试](../../crates/knowledge/tests/records.rs)。 |
| 检索、检索摘要、追问、历史与引用撤销 | [范围与摘要](../../crates/knowledge/src/scope.rs)、[上下文](../../crates/knowledge/src/native.rs)、[问答](../../crates/knowledge/src/chat.rs)、[流式响应](../../plugins/runtime-service/src/ai/http/stream.rs)、[隐私和版本测试](../../crates/knowledge/tests/native4.rs)。 |
| 本地文件状态、来源重映射与远程同步 | [数据来源逐项核对](S4-sources.md) 和 [来源测试](../../plugins/knowledge-base/service/sources/tests.rs)。 |
| Codex、ZCode、Antigravity、Claude Code、ChatGPT | [会话采集逐项核对](S4-agents.md)。包含筛选、增量、忽略、证据、重处理、复核和撤销。 |
| 设置与备份、模型与索引、MCP | [配置](../../plugins/settings/service/config.rs)、[离线模型 ZIP](../../plugins/runtime-service/src/ai/offline.rs)、[AI 服务](../../plugins/runtime-service/src/ai.rs)、[MCP 本地作用域](../../plugins/runtime-service/src/ai_tools/scoped.rs)。 |

## 与 1.x 的行为差异及验证范围

- 2.0 单独使用配置目录、数据文件、托盘、进程通信和右键菜单。旧版库不可直接挂载，既不导入旧配置，也不复用凭据。配置备份中可按组包含 AI 服务密钥，来源连接凭据和计划执行授权不迁移。2.0 的独立知识库目录有原生标记；数据库、原文、附件、会话并未加密。
- 收录确认与分类复核在知识库内完成。先核对文件和引用方式，收录后待审。AI 归类可在资料管理中单篇确认。用户选择模型前默认本地处理。私密资料只在本地管理和复核，公开检索、向量问答和外部工具均不返回私密版本。需重新发布才能建立新引用。旧轮次摘要使用最近三轮以外、最多十二轮的本地节选，追问只使用仍合格的证据。
- 文件扫描每批最多 200 个候选。单文件上限 100 MiB，单篇正文上限 512 KiB。复杂 PDF、扫描件、带宏的页面或受保护文档不保证能提取。截图、剪贴板 PNG 上限 3 MiB。文字识别依赖 Windows OCR 语言包，无法识别时保留图片线索供复核。单次视觉模型收录需额外确认，截图识别不自动联网。
- 资料发布后全文索引按设置更新。更换模型或增删资料后要重建向量索引。外部模型、连接器、下载和截图依赖目标环境。停止操作在批次、网络读取或文件块的检查点响应，已发出的网络请求无法撤回。计划同步依赖托盘，AI 会话自动检查依赖会话页面。
- 实机使用专用 2.0 配置和三份合成中文文档。已在原生窗口临时启用并移除该配置的 HKCU 三项菜单，校验命令行，并通过 Windows Shell 调用文件及目录的已注册命令。另经启动参数分别测试冷启动、同一实例追加、预览、收录、撤销和审核发布。没有对真实资源管理器的可见菜单逐一人工点击。旧库隔离使用临时目录模拟。模型和 Jira、Confluence 使用本地回环，未使用真实凭据、真实会话或用户知识库。
- 这是按源码核对和回归范围整理的映射。表中的一行代表功能有对应入口或处理路径，不能据此认定所有真实设备和服务均已实测。

## Windows x64 测试记录

2026-12-18，Rust 1.100.1。运行构建脚本的完整测试分支，228 项测试通过、0 项失败，46 条真实开发者工具沙箱命令通过。工作区格式与 Clippy 警告检查通过。重新解压生成的 ZIP，逐一核对 13 项 SHA-256，启动解压后的核心执行自检。依赖清单未检出 Electron、WebView、Chromium 或 Node 动态库。应用没有 Windows Authenticode 签名，插件使用项目本地开发签名。

- 文件名为 Doujiao2-Preview4-win-x64.zip，大小为 26,283,195 字节。测试包 SHA-256 为 F3F9D53EC4F68B558232B6EB36D37104105385E09EB2A5ADB370CCFB379CCEA6。
- [启用菜单](s4-final-shell.png) · [系统文件命令](s4-final-verb.png) · [系统目录命令与查重](s4-final-folder.png) · [菜单关闭后](s4-final-config.png)
- [多选预览](s4-final-preview.png) · [归档并待审](s4-final-ingest.png) · [撤销一项](s4-final-undo.png) · [审核发布](s4-final-records.png)
- [筛选](s4-final-range.png) · [本地问答](s4-final-answer.png) · [打开对应引用](s4-final-citation.png) · [时间线](s4-final-timeline.png) · [数据来源](s4-final-sources.png) · [会话默认状态](s4-final-agents.png)

修正收录结果状态后，再次测试托盘退出后重启、历史状态、单文件撤销与系统菜单。复核时原生预览和最近收录均已显示正确状态。

## 1.x 核心服务清单

行号取自本次核对时的 apps/host/src/main/kb/kb-service.ts。使用 1.x 原方法名便于搜索和复查。涉及 UI 的部分另行对比 plugins/knowledge-base/src/App.tsx 及其 13 个组件。

| 1.x 行号及方法 | 2.0 对应操作 | 代码位置 |
| --- | --- | --- |
| 473 · `onProgress` | 收录状态、每项结果和进度 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 1293 · `init` | 按当前 2.0 配置打开独立库并加载偏好 | [studio.rs](../../plugins/runtime-service/src/studio.rs) |
| 1316 · `registerShortcuts` | 为当前配置注册剪贴板和截图组合键 | [tray.rs](../../plugins/runtime-service/src/tray.rs) |
| 1362 · `unregisterShortcuts` | 禁用、卸载或退出时释放 | [tray.rs](../../plugins/runtime-service/src/tray.rs) |
| 1377 · `getShortcutStatus` | 核对注册状态，冲突时提示 | [tray.rs](../../plugins/runtime-service/src/tray.rs) |
| 1381 · `getConfig` | 读取本机受保护的收录和索引偏好 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 1385 · `getRootDir` | 当前库路径与自定义目录标记 | [storage.rs](../../plugins/knowledge-base/service/capture/storage.rs) |
| 1389 · `onAgentProgress` | 会话队列、进度、取消与错误 | [agents.rs](../../plugins/knowledge-base/service/agents/mod.rs) |
| 1406 · `getAgentClient` | 五类本地会话适配器 | [agents.rs](../../plugins/knowledge-base/service/agents/mod.rs) |
| 1435 · `getReadyRootDir` | 校验原生标记和数据库结构，拒绝 1.x 目录 | [storage.rs](../../plugins/knowledge-base/service/capture/storage.rs) |
| 1440 · `handleArgv` | 右键参数解析、加密队列和运行实例唤起 | [shell.rs](../../plugins/runtime-service/src/shell.rs) |
| 1446 · `captureClipboard` | 显式操作或已注册热键读取文本、文件或图片 | [clipboard.rs](../../plugins/knowledge-base/ui/capture/clipboard.rs) |
| 1489 · `captureScreenshot` | 启动系统截图，等待新的剪贴板图片，超时停止 | [clipboard.rs](../../plugins/knowledge-base/ui/capture/clipboard.rs) |
| 1506 · `ingestFile` | 单个文件预览、引用或复制 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 1512 · `ingestFiles` | 合并多选、去重、可停止的逐项队列 | [capture.rs](../../plugins/knowledge-base/ui/capture.rs) |
| 1562 · `ingestText` | 手动新建、剪贴板、编辑器及 MCP 文本待审 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 1583 · `ingestImageDataUrl` | 本机解码并归档剪贴板 PNG，文件可另行授权视觉模型 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 1601 · `openEntry` | 原生详情、修订、来源及导出 | [knowledge.rs](../../plugins/knowledge-base/ui/mod.rs) |
| 1627 · `search` | 全文、混合检索、组合筛选及翻页 | [scope.rs](../../crates/knowledge/src/scope.rs) |
| 1696 · `ask` | 摘录或全局模型、上下文、证据引用及增量显示 | [chat.rs](../../crates/knowledge/src/chat.rs) |
| 1737 · `cancelAsk` | 停止按钮，读流及写入前复核 | [progress.rs](../../plugins/runtime-service/src/progress.rs) |
| 1751 · `summarizeSearch` | 确认后归纳当前页最多十二项，每项先核对版本 | [scope.rs](../../crates/knowledge/src/scope.rs) |
| 1789 · `promoteSummaryToChat` | 再次核验原文后将摘要与引用转入问答 | [scope.rs](../../crates/knowledge/src/scope.rs) |
| 1794 · `listChats` | 列出最近对话 | [chat.rs](../../crates/knowledge/src/chat.rs) |
| 1799 · `getChat` | 历史翻页、早期摘要、引用回查 | [chat.rs](../../crates/knowledge/src/chat.rs) |
| 1804 · `renameChat` | 自定义对话标题并持久化 | [native.rs](../../crates/knowledge/src/native.rs) |
| 1809 · `deleteChat` | 二次确认删除对话及引用 | [lib.rs](../../crates/knowledge/src/lib.rs) |
| 1814 · `markSuperseded` | 标记取代关系、区分历史及有效资料 | [relations.rs](../../crates/knowledge/src/records/relations.rs) |
| 1823 · `getTimeline` | 时间线、日期范围与筛选 | [browse.rs](../../crates/knowledge/src/records/browse.rs) |
| 1829 · `getTopicEvolution` | 关联主题演进、相似资料与版本 | [browse.rs](../../crates/knowledge/src/records/browse.rs) |
| 1835 · `getTaxonomy` | 空间、目录、标签、类型与数量 | [browse.rs](../../crates/knowledge/src/records/browse.rs) |
| 1841 · `renameCategory` | 分类树重命名及子级更新 | [organize.rs](../../crates/knowledge/src/records/organize.rs) |
| 1870 · `renameTag` | 批量标签替换与去重 | [organize.rs](../../crates/knowledge/src/records/organize.rs) |
| 1883 · `listSourceStatuses` | 按状态或路径查看来源、缺失和内容变化 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 1924 · `syncSourceEntry` | 核对路径、重新提取、保留手动元数据 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 1942 · `syncSourceEntriesBatch` | 批量同步变更，可授权 AI 重处理 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 1981 · `onConnectorProgress` | 同步状态与任务进度显示 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2040 · `listConnectors` | 列出当前配置的远端来源 | [sources.rs](../../plugins/knowledge-base/service/sources/mod.rs) |
| 2045 · `saveConnector` | 新建和编辑、验证范围、单独保存凭据 | [sources.rs](../../plugins/knowledge-base/service/sources/mod.rs) |
| 2050 · `deleteConnector` | 移除连接器和对应授权 | [sources.rs](../../plugins/knowledge-base/service/sources/mod.rs) |
| 2102 · `testConnector` | 回环认证测试及手动检查 | [http.rs](../../plugins/knowledge-base/service/sources/http.rs) |
| 2123 · `listConnectorRemoteSpaces` | Confluence 空间选择 | [http.rs](../../plugins/knowledge-base/service/sources/http.rs) |
| 2136 · `listConnectorRemoteProjects` | Jira 项目选择 | [http.rs](../../plugins/knowledge-base/service/sources/http.rs) |
| 2149 · `getConnectorPreview` | 远端范围预览与已有项识别 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2212 · `importConnectorSelected` | 勾选新增、更新并确认入库 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2271 · `importConnectorUrl` | 从同源页面或工单地址导入 | [http.rs](../../plugins/knowledge-base/service/sources/http.rs) |
| 2322 · `syncConnectorNow` | 立即执行授权范围的同步 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2333 · `planConnectorSync` | 形成带失效时限和库身份的同步清单 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2340 · `executeConnectorPlan` | 检查范围和修订后应用选中项 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2356 · `getConnectorStatuses` | 凭据、连接、上次结果与计划状态 | [sources.rs](../../plugins/knowledge-base/service/sources/mod.rs) |
| 2362 · `fullReconcileConnector` | 全量核对与缺失资料处理 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2372 · `cancelConnectorSync` | 任务取消，停用与切库时中止后续请求 | [jobs.rs](../../plugins/knowledge-base/service/sources/jobs.rs) |
| 2404 · `openSourceFile` | 已确认的本地源文件交给系统打开 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 2420 · `revealSourceFile` | 在资源管理器中定位本地来源 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 2430 · `previewSourceRemapFromDialog` | 选新根目录，按大小和 SHA-256 预览匹配 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 2451 · `applySourceRemap` | 确认所选匹配，验证后写入位置 | [local.rs](../../plugins/knowledge-base/service/sources/local.rs) |
| 2463 · `selectDirectoryForIngest` | 原生目录选择 | [capture.rs](../../plugins/knowledge-base/ui/capture.rs) |
| 2486 · `scanDirectoryForIngest` | 递归扫描、跳过保护路径、识别重复 | [scan.rs](../../plugins/knowledge-base/service/capture/scan.rs) |
| 2494 · `ingestDirectoryBatch` | 按预览令牌和实际摘要逐项收录 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2525 · `getStatus` | 库、全文索引、向量、已发布和待审统计 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2631 · `updateConfig` | 右键菜单、快捷键、收录方式、阈值、AI 和索引 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2658 · `exportConfigForBackup` | 配置分组及加密备份，排除本机授权和来源凭据 | [settings.rs](../../plugins/settings/service/config.rs) |
| 2671 · `importConfigFromBackup` | 预检、确认、恢复，出错时回滚 | [settings.rs](../../plugins/settings/service/config.rs) |
| 2781 · `selectDirectory` | 在空目录新建，或复制数据库与附件后切换 | [storage.rs](../../plugins/knowledge-base/service/capture/storage.rs) |
| 2817 · `openExistingDirectory` | 验证已有 2.0 库，保留旧库 | [storage.rs](../../plugins/knowledge-base/service/capture/storage.rs) |
| 2865 · `listJobs` | 最近两百项收录结果、失败重试与撤销 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2874 · `listPendingEntries` | 按待审核、待 AI 归类和草稿筛选 | [browse.rs](../../crates/knowledge/src/records/browse.rs) |
| 2886 · `reprocessEntry` | 原文 AI 重新归类及变更审核 | [assist.rs](../../crates/knowledge/src/records/assist.rs) |
| 2895 · `undoJob` | 撤销未发生其他变更的待审收录，时限二十四小时 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2904 · `captureClipboardIngestResults` | 剪贴板收录状态和待审记录 | [capture.rs](../../plugins/knowledge-base/ui/capture.rs) |
| 2909 · `captureScreenshotIngestResult` | 截图文字与附件记录 | [capture.rs](../../plugins/knowledge-base/service/capture/mod.rs) |
| 2914 · `rebuildIndex` | 重建全文与当前模型向量索引 | [settings.rs](../../plugins/settings/service/config.rs) |
| 2922 · `pauseIndex` | 暂停新资料写入全文索引 | [native.rs](../../crates/knowledge/src/native.rs) |
| 2928 · `resumeIndex` | 恢复时按可用版本重建全文索引 | [native.rs](../../crates/knowledge/src/native.rs) |
| 2935 · `downloadModel` | 全局 AI 服务下载和文件校验 | [settings.rs](../../plugins/settings/service/config.rs) |
| 2946 · `cancelModelDownload` | 逐块检查取消并放弃未完成的临时文件 | [progress.rs](../../plugins/runtime-service/src/progress.rs) |
| 2950 · `importModel` | 离线 ZIP 或指定目录导入，校验预置文件摘要 | [offline.rs](../../plugins/runtime-service/src/ai/offline.rs) |
| 2981 · `dispose` | 窗口清理、停止任务、注销热键、退出托盘 | [main.rs](../../plugins/runtime-service/src/lib.rs) |
