# 豆角 1.x → 2.0 插件功能迁移对照表

豆角功能迁移核对 · 2026-12-20　|　Windows x64　|　1.x 1.7.1 工作区 → 2.0 Preview 13 工作区及发行目录

**Preview 14 交互补充**　下表保留迁移基线。列表中的“分页”描述后端分批，现行验收统一使用[连续滚动规范](../UI.md#列表与后台资源)。文件工作区、知识库、设置、视频下载器、Samba、时光相册、剪贴板、图片编辑器图库及对象存储要核对跨批、结束、错误重试与隐藏恢复。独立窗口、文档编辑段落、时间导航和图片切换保留原语义。参考[本版实测](../../tests/reports/S14.md)和[资源对照](../../tests/reports/memory14.md)。

**十六个已有插件**　550 个操作中，515 项有对应实现，33 项部分对应，2 项保留隔离差异。原有八个插件的 43 项见[逐项复核](preview11.md)。Preview 11 新增剪贴板历史、局域网快传、图片编辑器和文件暂存岛，共 61 项。本次新增四个插件，共 100 项。另有 4 个旧插件尚无独立入口，共 95 项。宿主的 29 项另列。

**范围调整**　内置浏览器 `browser`、轻便记事本 `notepad` 和 C 盘清理 `disk-cleaner` 均已排除。三者不建功能页、不计缺口、不列开发任务。保留旧版文件。其他插件的外部链接、平台登录、Markdown 与知识库资料仍按各自用途核对。

这是源码核对文档。表内编号用于追溯和复验，不能换算成开发完成率。

**查阅入口**　[十六个已有插件](#十六个已有插件)　·　[其他四个插件](#尚无独立入口的插件)　·　[宿主](#公共宿主)　·　[差异索引](gaps.md)　·　[接口反查](interfaces.md)　·　[知识库方法](knowledge-methods.md)　·　[核对口径](#核对口径)

## 界面迁移验收

所有迁移插件须执行 [UI 与交互规范](../UI.md) 和 [检查清单](../UI.md#交付检查)。每个已有入口保留功能编号，核对普通、窄窗、黑色、重开、弹出收回和键盘流程。新增操作写清原功能、接入的公共组件、示例数据和预期结果。所有界面均使用公共主题，清单声明图标、中文、拼音和首字母。用 `tests/ui-contract.py` 检查接入，在新解压包的隔离桌面完成实际交互。仅样式变化不提高功能等价计数。

## 十六个已有插件

点击插件名查看每一项的旧版操作、现有行为、差异、复验条件与源码位置。功能编号如 [KB-002](knowledge-base.md#L22) 可直接搜索。

| 原范围 → 2.0 插件 | 1.x 来源或版本 | 核对项 | 有对应实现 | 部分对应 | 缺少功能 | 待核实 | 隔离保留 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [知识库](knowledge-base.md) `knowledge-base` | [1.7.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/knowledge-base/manifest.json) | 151 | 133 | 17 | 0 | 0 | 1 |
| [Markdown 编辑器](markdown-editor.md) `markdown-editor` | [1.5.4](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/manifest.json) | 42 | 38 | 4 | 0 | 0 | 0 |
| [文件工作区](file-workspace.md) | 宿主与编辑器 | 23 | 21 | 2 | 0 | 0 | 0 |
| [开发者工具](dev-toys.md) `dev-toys` | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/manifest.json) | 36 | 33 | 3 | 0 | 0 | 0 |
| [应用设置与全局 AI 服务](settings.md) | 宿主内设 | 60 | 54 | 5 | 0 | 0 | 1 |
| [视频下载器](downloader.md) `video-downloader` | [1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/manifest.json) | 13 | 12 | 1 | 0 | 0 | 0 |
| [Samba 文件管理](samba-manager.md) `samba-manager` | [1.0.3](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/samba-manager/manifest.json) | 17 | 17 | 0 | 0 | 0 | 0 |
| [时光相册](time-album.md) `time-album` | [1.8.2](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/manifest.json) | 47 | 47 | 0 | 0 | 0 | 0 |
| [剪贴板历史记录](clipboard-history.md) `clipboard-history` | [1.2.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/manifest.json) | 12 | 12 | 0 | 0 | 0 | 0 |
| [局域网快传](lan-transfer.md) `lan-transfer` | [1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/manifest.json) | 14 | 14 | 0 | 0 | 0 | 0 |
| [轻量图片编辑](image-editor.md) `image-editor` | [1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/manifest.json) | 21 | 20 | 1 | 0 | 0 | 0 |
| [桌面文件暂存岛](drop-shelf.md) `drop-shelf` | [1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/manifest.json) | 14 | 14 | 0 | 0 | 0 | 0 |
| [远程协助](remote-assist.md) `remote-assist` | [1.2.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/remote-assist/manifest.json) | 33 | 33 | 0 | 0 | 0 | 0 |
| [AI 视频分析](video-analyzer.md) `video-analyzer` | [1.4.10](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/video-analyzer/manifest.json) | 31 | 31 | 0 | 0 | 0 | 0 |
| [对象存储管理](object-storage.md) `object-storage` | [1.0.5](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/manifest.json) | 20 | 20 | 0 | 0 | 0 | 0 |
| [屏幕录制与 GIF](screen-recorder.md) `screen-recorder` | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/manifest.json) | 16 | 16 | 0 | 0 | 0 | 0 |
| **十六个插件合计** |  | 550 | 515 | 33 | 0 | 0 | 2 |

### 本轮补齐与使用限制

- 远程协助 33 项、AI 视频分析 31 项、对象存储 20 项、屏幕录制与 GIF 16 项分别按完整流程核查。这里的“有对应实现”只表示代码和交互可达。真实账号、跨设备、外部平台、音视频设备与实际性能仍应以[测试报告](../../tests/reports/S13.md)为准。
- [时光相册](../../tests/reports/album13.md)追加旧人像分组无损修复和回忆缩略图，[Samba](../../tests/reports/samba13.md)追加空域、自定义端口及凭据更新场景。

- [逐项核查](preview10.md)列出知识库、编辑器、文件工作区、开发者工具和设置原来缺少的 31 项。复验时区分资源管理器的文件收录、编辑器的全文收录和右键收录选区。
- 应用设置为可升级、可回滚的内置系统插件。公共配置和后台服务已独立。关闭窗口会撤销临时工具授权，快捷键和已启用的 MCP 服务继续运行。
- 时光相册有右侧悬浮时间轴、独立的“照片地图”和“旅行分组”入口。地图默认离线。视频下载器保留系统浏览器显式授权。Samba 视频支持拖动定位和精确跳转。
- [差异索引](gaps.md)保留引擎差异、受控操作及版本隔离的范围。[验收记录](../../tests/reports/S13.md)区分源码、自动测试与待体验的项目。

## 尚无独立入口的插件

以下 4 个插件以 1.x 源码为基准逐项列出。个别基础能力已被知识库、应用设置或其他插件使用，例如 OCR、文件读写或模型调用。这里统计能否从原插件完成相应流程。点击插件名可查看具体操作和复验条件。

| 1.x 插件及 ID | 源码版本 | 随包版本 | 市场最高记录 | 未迁移项 | 功能范围 |
| --- | --- | --- | --- | --- | --- |
| [智能助手](ai-assistant.md) `ai-assistant` | [1.0.4](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/manifest.json) | 1.0.4 | 1.0.1 | 51 | 授权目录、会话、审批、场景、工具、审计、计划任务和撤销 |
| [音视频转换](media-converter.md) `media-converter` | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/media-converter/manifest.json) | — | 1.0.0 | 13 | 转码、音频、GIF、快剪、压缩、队列与取消 |
| [OCR 文字识别](ocr-recognizer.md) `ocr-recognizer` | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/manifest.json) | — | 1.0.0 | 12 | 识别工作台、离线与视觉引擎、文字整理、历史和导出 |
| [屏幕贴图标注](screen-pin.md) `screen-pin` | [1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-pin/manifest.json) | 1.1.0 | 1.0.1 | 19 | 创建、独立贴图、穿透、标注、输出与入库 |
| **合计** | — | — | — | 95 | 逐项见各页 |

## 公共宿主

宿主的 [宿主、插件中心与公共接口](host.md) 单列，覆盖插件发现、市场、安装、升级、启停、授权、主窗口和托盘。2.0 可从本地安装签名包并独立升级、回滚。侧栏现支持跨区拖动、置顶、折叠和搜索，Ctrl + B 留给加粗。在线市场、权限增量提示和统一下载抽屉等流程仍有缺口。

| 范围 | 核对项 | 有对应实现 | 部分对应 | 缺少功能 | 待核实 | 隔离保留 |
| --- | --- | --- | --- | --- | --- | --- |
| [宿主、插件中心与公共接口](host.md) | 29 | 12 | 8 | 8 | 0 | 1 |

本次共核对 **674 项**，包括现有十六个插件的 550 项、其他 4 个插件的 95 项和公共宿主的 29 项。其中有相互依赖的操作，例如编辑器提交 Git 和工作区写入 Git，从两个入口分别核对。合计表示表格行数，不能当作去重的底层能力或独立开发任务数。

## 发行范围

1. 旧版以 [宿主 1.7.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/package.json)、各插件源码和清单为准。原目录有 21 份插件清单。与 [随包清单](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/plugins/bundled-plugins.json) 及 [市场清单](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/registry/plugins-registry.json) 取并集后没有新增 ID。两份清单原有 13 和 20 个 ID，按当前范围筛选后分别为 12 和 17 个。市场最高记录取本地清单里每个 ID 的最高版本，未请求在线市场。

2. 纳入的 18 个旧插件中，14 个存在同名 2.0 插件（含 `video-downloader`、`samba-manager` 与 `time-album`），另 4 个没有。文件工作区取自旧宿主工作区服务与编辑器，应用设置取自旧宿主设置和全局 AI，二者没有旧版同名独立清单。因此共有 20 个功能页，覆盖 18 个保留插件和 2 组从宿主拆出的功能，另附 1 个公共宿主页。

3. 2.0 按 [构建目标](../../build.ps1)、[架构分工](../../ARCHITECTURE.md#当前插件)、十六份 app.json 与本地 Preview 13.1 完整包中的实际 .djn 文件核对。`panel`、`runtime-window`、`runtime-service` 和文档处理组件按依赖归入业务功能。升级样例与旧版测试包不重复计数。

| 已交付插件 | 1.x 源码版本或归属 | 随包版本 | 市场最高记录 | 2.0 清单和包文件 | 界面方式 |
| --- | --- | --- | --- | --- | --- |
| [知识库](knowledge-base.md) | [1.7.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/knowledge-base/manifest.json) | 1.7.1 | — | [knowledge-base-2.7.0.djn](../../plugins/knowledge-base/app.json) | 原生模块 API 3 |
| [Markdown 编辑器](markdown-editor.md) | [1.5.4](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/manifest.json) | 1.5.4 | 1.5.2 | [markdown-editor-2.7.0.djn](../../plugins/markdown-editor/app.json) | 原生模块 API 3 |
| [文件工作区](file-workspace.md) | 宿主与编辑器 | — | — | [file-workspace-2.7.0.djn](../../plugins/file-workspace/app.json) | 界面协议 API 2 |
| [开发者工具](dev-toys.md) | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/manifest.json) | — | 1.0.0 | [dev-toys-2.7.0.djn](../../plugins/dev-toys/app.json) | 界面协议 API 2 |
| [应用设置与全局 AI 服务](settings.md) | 宿主内设 | — | — | [settings-2.8.2.djn](../../plugins/settings/app.json) | 原生模块 API 3 |
| [视频下载器](downloader.md) | [1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/manifest.json) | 1.0.1 | 1.0.0 | [video-downloader-2.7.0.djn](../../plugins/video-downloader/app.json) | 原生模块 API 3 |
| [Samba 文件管理](samba-manager.md) | [1.0.3](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/samba-manager/manifest.json) | — | 1.0.3 | [samba-manager-2.8.2.djn](../../plugins/samba-manager/app.json) | 原生模块 API 3 |
| [时光相册](time-album.md) | [1.8.2](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/manifest.json) | 1.8.2 | 1.3.0 | [time-album-2.8.0.djn](../../plugins/time-album/app.json) | 原生模块 API 3 |
| [剪贴板历史记录](clipboard-history.md) `clipboard-history` | [1.2.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/clipboard-history/manifest.json) | 1.2.1 | 1.0.3 | [clipboard-history-2.7.0.djn](../../plugins/clipboard-history/app.json) | 原生模块 API 3 |
| [局域网快传](lan-transfer.md) `lan-transfer` | [1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/manifest.json) | 1.1.0 | 1.0.1 | [lan-transfer-2.7.0.djn](../../plugins/lan-transfer/app.json) | 原生模块 API 3 |
| [轻量图片编辑](image-editor.md) `image-editor` | [1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/image-editor/manifest.json) | — | 1.1.0 | [image-editor-2.7.2.djn](../../plugins/image-editor/app.json) | 原生模块 API 3 |
| [桌面文件暂存岛](drop-shelf.md) `drop-shelf` | [1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/manifest.json) | 1.0.1 | 1.0.0 | [drop-shelf-2.7.0.djn](../../plugins/drop-shelf/app.json) | 原生模块 API 3 |
| [远程协助](remote-assist.md) `remote-assist` | [1.2.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/remote-assist/manifest.json) | 1.2.1 | 1.0.2 | [remote-assist-2.8.2.djn](../../plugins/remote-assist/app.json) | 原生模块 API 3 |
| [AI 视频分析](video-analyzer.md) `video-analyzer` | [1.4.10](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/video-analyzer/manifest.json) | 1.4.10 | 1.4.9 | [video-analyzer-2.8.0.djn](../../plugins/video-analyzer/app.json) | 原生模块 API 3 |
| [对象存储管理](object-storage.md) `object-storage` | [1.0.5](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/manifest.json) | 1.0.5 | 1.0.4 | [object-storage-2.8.0.djn](../../plugins/object-storage/app.json) | 原生模块 API 3 |
| [屏幕录制与 GIF](screen-recorder.md) `screen-recorder` | [1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/manifest.json) | — | 1.0.0 | [screen-recorder-2.8.2.djn](../../plugins/screen-recorder/app.json) | 原生模块 API 3 |

例如知识库随 1.x 主程序内置，在当前本地市场清单中缺席。Markdown 编辑器源码和随包为 1.5.4，市场只记录到 1.5.2。用户操作均以工作区源码为准。下载器清单 ID 为 `video-downloader`，源码文件夹为 `downloader`。

## 核对口径

每行围绕一项可观察的操作及其结果。先读 1.x 页面、菜单、快捷键、SDK、宿主处理或本机服务，再查 2.0 打包目标、界面事件、服务分发、计算模块和存储行为。相同入口下的参数分支可合成一行，关键流程、权限、持久化和失败恢复分行记录。每一项都有旧端定位、当前判断和可重复检查的条件。

| 状态 | 本表采用的判断方式 |
| --- | --- |
| 有对应实现 | 有对应入口和主要处理路径。仍需验证运行结果、边界条件和真实操作体验。 |
| 部分对应 | 部分步骤存在，旧版的模式、范围、触发条件、输出或交互有差异。 |
| 缺少功能 | 已有该插件或宿主能力，但在当前相应模块内未找到同等用户流程。隐私等有意改变的产品行为也记录差异。 |
| 未迁移 | 没有对应独立插件或可完成原工作流的入口。每个保留的旧功能仍列出复验要点。 |
| 待核实 | 已有相关控件或代码，静态证据不足以判断核心交互。本轮 [MD-027](markdown-editor.md#L68) 已找到撤销和重做的明确入口。 |
| 按隔离约束保留差异 | 明确保持两版数据、配置、安装记录隔离。作为回归边界保留，不要求打通旧数据。 |

**读表方法**　源码列如 `旧K·1440` 表示该页文件索引中旧 K 文件的第 1440 行。点击编号或源码链接跳转。旧版代码链接指向 1.x 仓库在 1.7.1 的固定提交，新版代码链接按当前文档目录解析。行号可能随版本变动，必要时按方法名定位。若查看器不支持行号锚点，可在文件索引找到路径，再按行号或功能 ID 搜索。未迁移项以旧源码、2.0 发行范围和现有入口交叉判断，缺失项给出的新端位置可能仅是相近实现。

**覆盖复核**　[知识库服务反查](knowledge-methods.md)将 78 个公开实例方法映射到功能项。[公共接口反查](interfaces.md)将迁移范围内的 20 组 266 个权限请求与注册处理函数配对，附保留范围内 13 个旧 MCP 工具和开发者工具 46 个新命令。接口可达性、实现范围和用户能否完成操作需分别核对。附表不计入 674 行。

## 证据与限制

- [Preview 13.1 验收记录](../../tests/reports/S13.1.md)覆盖安卓来访、Samba 缩略图、录制工作台和应用设置分组。
- [Preview 13 验收记录](../../tests/reports/S13.md)列出四个新插件、应用设置、时光相册和 Samba 的验证范围。
- [Preview 12 验收记录](../../tests/reports/S12.md)记录上版界面和签名包。[Preview 11 验收记录](../../tests/reports/S11.md)记录上一轮业务迁移。原有行号为代码审计时的定位点，后续修改可能使行号偏移。

- [Preview 9 验收记录](../../tests/reports/S9.md#验收证据)记载了此前的签名包安装、独立升级和回滚、窗口复用与弹出、工作区打开和保存，以及通过 `--kb-ingest` 发起的预览、收录和待审检查。这些证据仅对应报告列出的样本。

- [旧阶段知识库记录](../../tests/reports/S4-knowledge.md#与-1x-的行为差异及验证范围)涉及临时菜单注册及 Shell 调用。[AI 会话](../../tests/reports/S4-agents.md)和[来源同步](../../tests/reports/S4-sources.md)有合成数据或回环服务证据。需在当前版本分别补实机点击、不同来源格式、真实服务授权和结果验证。

- 本次没有逐条运行上述复验步骤。特别是 Windows 资源管理器实际点击、实体快捷键、中文输入、第三方模型与服务、远控设备、长时任务和恢复行为，仍需独立测试。表中“有对应实现”不能据此改写为测试通过。

- 范围依据源码核对，运行结果按验收报告列示。未连接用户账号，未读写用户配置、数据库和真实知识资料。后续如复验，沿用 [2.0 隔离规范](../../CONTRIBUTING.md#工作区与数据)，使用独立配置、合成样本和临时目录。

## 历史比对基线（Preview 9）

两个工作区均有基线提交之外的文件，提交号仅用于定位。下列指纹按相对路径排序，依次拼接 UTF-8 相对路径、一个空字节及文件内容的 SHA-256 原始摘要，再对拼接结果取 SHA-256。指纹用于识别源码快照，文件数不代表逐行审阅量。

- 1.x 使用原仓库 main 基线 `aa9fc34`。宿主、SDK、视频解析及插件源码中的 TS、TSX、JS、JSON、CJS、MJS、Vue 文件，加各版清单、旧宿主版本文件和市场清单，共 473 份。原目录的完整指纹用于验证只读范围，不改变迁移排除项。
  `238610f7638c6860958e5e354d9acd19b768a1a7c04e81224c01bf9129a0fea2`

- 2.0 当时位于原工程的 `desktop-v2` 目录，历史比对基线 `37b6252`。统计 crates、runtime、native、plugins 中的 Rust、SQL、TOML、app.json，排除构建目录，另含构建脚本、README 和架构说明，共 229 份。
  `561e1c564c9aa12c000e0b5a2ce7b18fe933d773d9f3fc9327f59481a412fba6`

- 本地发行包 `Doujiao2-Preview9-win-x64.zip` 的 SHA-256 与 [发行记录](../../tests/reports/S9.md#L16) 一致。仅核对存档及其五个包名，未重新构建，也未证明当前每份工作区文件都与旧二进制逐字对应。
  `1a8648d44256212fb460187adca296ab2dab1d9e2946189ae077ab47702c110f`
