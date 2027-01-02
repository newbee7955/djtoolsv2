# 豆角 2.0 项目规范

适用于豆角 2.x 独立源码仓库。先看 [开发入口](AGENTS.md) 和 [当前架构](ARCHITECTURE.md)。以下约定用于新开发和评审，已经测过的项目以对应版本的 [验收报告](tests/reports/S11.md) 为准。

## 架构决策原则

2.x 遵循 [ADR 001 和 ADR 002](ARCHITECTURE.md#架构决策记录)。Win32 轻量宿主提供统一主窗口、标签页和可选独立窗口。插件拥有业务和界面，按需启动独立的渲染进程，复用一套签名的 GPUI 运行时。应用设置、公共配置与公共后台服务各自独立，保持与 1.x 完全隔离。功能完善、故障修复和局部性能优化直接在这个边界内完成。

涉及宿主职责、公共服务归属、配置访问权限、渲染进程模型、插件接口或安装升级边界的重大调整，按以下顺序作出决定。

1. 用可复现的用户场景和基线数据量化问题。列出性能、稳定性、兼容性和交付成本，说明样本限制。
2. 利用分段测量、日志和可重现测试确认根因，分清假设、源码推断和实测。不得用未经验证的数字承诺收益。
3. 先尝试现有边界内的局部优化，说明仍不能满足的具体需求。
4. 在独立原型验证备选方案。沿用原发行包、硬件、样本和指标，比较相同操作，保留原始数据和失败样本。
5. 用相同标准比较维持现状、局部改动和迁移。把性能收益与迁移代价、维护成本、故障范围和用户体验放在一起评估。
6. 验证功能、未保存状态、版本兼容、故障隔离、安装升级与回滚，以及 1.x 隔离。保留可恢复的上一版本和回退步骤。
7. 在架构文档追加决策记录，写明日期、问题、证据、备选、取舍、结论、复评条件与验收结果。保留旧记录。重大重构取得用户明确确认后再实施。证据不足时维持基线。

## 共享运行时变更规则

- 业务布局、交互回调、文档状态和业务数据由相应插件管理。公共配置遵循下节规则。共享渲染层只承载通用 UI 能力。不得把插件特有的页面或业务判断编进宿主和公共渲染器。
- 新增的运行时组成文件、界面模块和控制器都要经过签名与内容校验。核对兼容版本，避免依靠系统搜索路径选择未经验证的动态库。运行时不可用时保留原安装。
- 迁移复杂界面时保留原编辑、预览、设置和知识操作。新旧版使用独立配置、同一组临时样本和相同测量条件。逐插件验证安装、启动、更新、回滚、损坏拒绝和同伴窗口存活。
- 测量使用完整发行包，启动、内存和交互分别说明计时起止、进程范围、采样与局限。按版本留存原始读数和结果，不以包变小代替运行表现。

## 公共配置与系统服务

先按[调用边界](ARCHITECTURE.md#公共配置与服务调用)确定代码归属，再按[验证矩阵](#验证矩阵)检查。

### 系统插件保护

- `settings` 是受保护的内置系统插件。保持 [app.json](plugins/settings/app.json) 中的 `background: false`。允许关闭、重开、独立升级和回滚。普通随包插件仍允许停用、卸载和重装。
- 复用 [system_plugin 和 check_action](native/src/lib.rs)。插件中心隐藏停用和卸载操作，宿主在停止目标进程前拒绝非法操作，`Store::change` 在修改安装状态前再次检查。不得依赖可修改的清单字段或仅隐藏按钮。
- 沿用 [初始化与迁移规则](ARCHITECTURE.md#系统插件与配置迁移)。有签名随包副本时修复缺失的应用设置。保留普通插件的停用、卸载和用户主动回滚选择。
- 在新解压的完整包和在线包上运行 `py -3 -B tests/perf/host_recovery.py <完整包的 dj-core.exe> --online <在线包的 dj-core.exe>`。检查首装中断后重试、同签名修复和混合目录。用 `native/tests/activation.rs` 验证无效插件变更不会关闭公共服务。同版本修复仅接受原签名内容，修改插件内容后正式发行仍需递增版本。

### 增加共享配置

1. 先明确配置属于哪个插件、由谁写入、哪些调用方读取、何时生效。单插件的任务状态与缓存留在插件内。需要跨插件共享的偏好在 [dj-profile](crates/profile/src/lib.rs) 定义类型化访问入口。
2. 控制器从当前 profile 获取根目录，按需调用 `paths`、`media`、`network`、`options` 等函数。例如播放只需媒体工具时读取 `media`，不要初始化完整设置服务。不要通过启动设置窗口、连接设置专用管道或让宿主解析业务文件来取得偏好。
3. 只读取所需字段。新增字段提供兼容的缺省值，写入方保留其他配置组。只读返回的部分字段不能作为完整配置写回。密钥由控制器通过 [vault](crates/profile/src/vault.rs) 保护，界面和日志不接收已保存的明文密钥。
4. 按用途选择初始化、动作触发时重读或文件变更刷新。主题复用 `dj_visual::Watcher` 与 `dj_profile::ThemeWatch`。字段损坏时明确提示受影响的操作，保留原文件。验证其他配置和无关功能仍可用。

### 增加后台任务或工具

- 需要跨窗口持续运行的公共任务归 [dj-services.exe](plugins/runtime-service/src/services.rs)。全局唤起、已启用的本地 MCP 和用户允许的启动检查在这里运行。知识库收录、计划同步、下载队列等业务任务由对应插件管理。关闭应用设置不能停止公共服务。
- 服务以当前配置和宿主进程为生命周期边界。保留宿主与服务的发行签名检查、管理管道的本机限制和对端进程校验。管道只接受当前应用设置控制器。更改协议时同时考虑独立升级和回滚后的控制器，无法兼容时明确拒绝请求。
- 新增工具说明允许访问的资源和授权期限，并在执行时检查目标插件和授权状态。Markdown 文件、知识库、区域截图、剪贴板历史授权随设置连接断开而撤销。测试关闭、意外断连和重连，不能因 MCP 仍在运行就沿用已失效的授权。
- 其他插件的业务能力复用 [Link](plugins/runtime-service/src/links.rs) 或 [受限 RPC](plugins/runtime-service/src/bridge.rs)。每个接收端负责验证自己的输入与访问权限，宿主只负责系统交互、验签与生命周期管理。

## 插件窗口和后台资源

- 确认新监听、网络服务或快捷键的授权和释放时机。剪贴板历史只在明确开启后监听。停止局域网快传时断开传输并撤销会话。编辑器和暂存岛不得将界面热键写进宿主。
- 暂存岛的抽屉和工作台共用控制器，拖入的原路径不归插件所有。拖出仅复制，清理只删除托管副本。测试同时覆盖重名、批量失败回退和不覆盖目标。
- 新插件进入老配置时区分首次引入和用户主动卸载。用旧发行目录的隔离配置验证停用、卸载、回滚和再次启动。公共配置与独立服务保持向后兼容。

## 工作区与数据

- 在独立工作树开发。开始前确认当前路径、分支和已有修改。所有源码、构建脚本、锁文件、测试和产物都属于 2.0。对照 1.x 功能时只读源码，不在旧工程运行构建、迁移或安装，也不覆盖旧包。
- 通过统一的 profile 解析函数获取数据根目录。2.0.4 默认使用 `%LOCALAPPDATA%\Doujiao2\profiles\default`。不扫描或导入 1.x 及更早历史测试配置，不复用 1.x 的应用标识、系统菜单、启动项、互斥体和数据目录。更换持久化格式时写明兼容、备份和恢复方案。
- 自动化使用临时 `APPDATA` 和 `LOCALAPPDATA`、独立配置名、合成文件、可清理的进程。测试系统集成要有针对测试项的清理路径。不得用真实用户文档、密钥和数据库做可写夹具。
- 保留其他人的改动。只交付当前任务所需文件。排除 `build/local.key`、令牌、真实内容、调试输出、构建缓存和分发二进制。签名密钥由发行方保管，不同密钥构建的包不能混装。

## 分层和界面

所有存量、新增和迁移插件必须遵守 [UI 与交互规范](docs/UI.md)。在需求评审和合入前分别核对语义颜色、控件复用、清单、快捷键和交付检查。需要新增视觉能力，先在 `dj-visual` 或共享组件补实现和测试，再在业务界面使用。

| 改动 | 归属 | 约束 |
| --- | --- | --- |
| 系统窗口、导航、标签、托盘和插件管理 | `native/` | 按清单生成导航，保持独立 Cargo 工作区。不得链接 GPUI、数据库或业务 crate。 |
| 主题、图标与通用交互 | `crates/visual`、`runtime/ui/src/kit.rs`、`native/src/paint.rs` | 宿主只依赖轻量的视觉数据和 Win32。两条插件路径共用组件。禁止业务层按 RGB 查表切换主题。 |
| 应用设置 | `plugins/settings/` | 管理偏好、全局模型、场景、授权、备份和更新入口，窗口按需打开。 |
| 公共配置 | `crates/profile/` | 提供类型化读写和凭据保护，控制器及公共服务按需使用。 |
| 公共后台服务 | [服务入口](plugins/runtime-service/src/bin/services.rs)、[管道与生命周期](plugins/runtime-service/src/services.rs) | 每个配置一个无界面进程，随完整发行包发布。 |
| 通用控件和事件 | `runtime/protocol`、`runtime/ui` | 只表达可复用能力。严禁按插件 ID 判断业务行为。 |
| 窗口接入 | `runtime/dock.rs`、`native/src/center.rs`、`native/src/panes.rs` | 接入时验证窗口身份和生命周期。不得在窗口回调里重入可变工作区。 |
| 插件布局、动作、命令和服务 | `plugins/<id>/ui`、`plugins/<id>/service` 和对应业务 crate | 入口使用明确的 feature。按实际打包路径测试，避免只修改旧入口。 |
| 受限计算 | `crates/plugin-sdk`、`crates/supervisor` 和对应 worker | 限制输入、输出、耗时与访问能力。异常不得结束宿主。 |

1. 默认从左侧切换，右侧每个插件一个主标签。应用设置同样处理。重复激活应定位已有界面，已弹出的保持独立。弹出和收回移动原视图，保留文档、选区、输入、滚动和任务状态。关闭前让插件处理未保存内容。
2. 主窗口负责全局导航，插件内部只展示自身操作。知识问答归知识库，全局模型和场景配置归应用设置。插件中心负责插件安装和升级，主程序更新从应用设置发起。避免在业务页面重复实现这些入口。
3. 保持中文可读、键盘和鼠标可操作、缩放后边界可见。为加载中、空数据、禁用、权限不足和失败提供可执行的中文提示。长操作离开 UI 线程，处理超时、取消、过期结果和窗口被关闭的情况。
4. 在 Rust 中优先用有类型的数据、受控资源生命周期和明确错误。Win32 的 `unsafe` 集中在边界，说明句柄归属、跨线程与销毁顺序。日志不输出正文、令牌或私密路径。协议输出流留给协议，诊断使用独立通道。
5. 使用 Rust + Win32 + GPUI + GPUI Kit。保留 Cargo 锁文件，限定依赖和 feature。禁止引入 Electron、WebView2 或内置浏览器。依赖变动要评估打包大小、许可证和运行时兼容性。

## 增加或升级插件

1. 确定唯一、稳定的 `id`，小写字母开头，后续可用小写字母、数字和连字符，总长 1 至 60，避开 Windows 保留设备名。`settings` 仅供应用设置使用，`system-services` 是公共服务进程标识，禁止用作插件 ID。填写 `plugins/<id>/app.json` 的标题、摘要、顺序、后台策略和数字三段版本。在清单声明 `icon`、中文与拼音和首字母 `keywords`，有快捷入口时填写受限的 `actions` 并验证首次打开和重复调用。参考 [文件工作区](plugins/file-workspace/app.json)。
2. 当前内置插件统一使用共享运行时。通用表单或列表采用 API 2。补充 `runtime.api` 和 `runtime.min`，通过 `ui/surface.rs` 构造界面，控制器校验动作并管理业务状态。需要新控件时先扩展通用协议和双向测试，再声明新的最低运行时。复杂原生界面采用 API 3。视图编译为独立 `view.dll`，只通过 `dj_open_view_v1` 入口接入。模块和控制器同包升级，完整保留主窗口接入协议。打包器写入经校验的 GPUI 文件摘要。
3. 接入控制器或窗口和服务的 feature、入口及依赖，核对 [构建脚本](build.ps1) 的 `ValidateSet`、`$modes`、构建目标和配套 worker。如果有受限模块，补齐 `tools/xtask`、打包版本和签名。同步内置清单、测试枚举、数量断言和文档。新安装的插件无需向宿主添加业务分支。
4. 在接收端重新校验来源、动作、参数、权限和数据路径。用有时效的链接传递跨插件请求，避免把正文或密钥放在命令行。插件不存在、未启用、协议不兼容或签名无效应明确报错。
5. 更新时增加版本号，用同一发行密钥签名。禁止覆盖同版本的不同内容。保持旧版本可读的数据格式或提供迁移与恢复路径。回滚只切换程序版本。对运行中的目标、其他插件和后台任务分别验证。
6. `-UpgradeSample` 在各插件清单版本的补丁号上加一，例如为知识库 2.11.4 生成 2.11.5 样本，为远程协助和 Samba 的 2.10.4 生成 2.10.5 样本。样本有独立的构建标记，只能在临时配置中用于测试，不随正式版分发。

### 知识库升级检查

`tests/perf/knowledge_directory.py` 默认用独立临时配置依次检查目录收录、暂停后撤销勾选、私密预览期间新请求排队和收录日志失败回滚。可用 `--case directory|pause|incoming|receipt` 单独复核。以收录日志、资料头版本和正文一致为完成条件。

知识库 2.11.4 与签名提取组件 2.0.2 一起打包。核对 `crates/catalog/src/lib.rs`、`plugins/documents/src/knowledge.rs` 和 `build.ps1` 中的组件版本。单独升级时也要检查旧配置已激活的提取组件。保留旧包和升级前的合成库副本。

用 `tests/perf/knowledge_policy.py` 复核保存、试跑和恢复继承后的界面与数据库。用 `tests/perf/rich.py` 检查收录浮卡确认后，资料管理自动显示待审资料。用 `tests/perf/knowledge_directory.py <dj-core.exe> --screens <新目录>` 检查目录批量核对、取消与单文件确认。加 `--upgrade <djn>` 可先独立升级知识库。用 `tests/perf/knowledge_upgrade.py` 分别从 2.10.1、2.11.0、2.11.1、2.11.2 和 2.11.3 升级、回滚、再次升级，通过 `--from-version` 指定起始版本。已暂停的问答在本机历史中仅供回顾，重命名和自动续载后应保持同一顺序。

普通升级样本用 `tests/portable.ps1` 默认检查控制器和视图均被替换。若只更新 API 3 的窗口，例如知识库 2.11.1 升至 2.11.2，追加 `-UiOnlyUpgrade knowledge-base`。指定插件必须提供下一补丁版本的样本，控制器哈希须相同，视图哈希须不同。回滚与损坏包检查保持不变。

运行 `cargo test --locked -p dj-knowledge-model -p dj-knowledge -p dj-studio -p dj-catalog` 与 `cargo test --locked -p dj-documents --bin dj-knowledge`，并用本地测试签名公钥跑 `dj-plugin-service` 的 `knowledge` 功能测试。检查错误编号无回填、筛选前置、两端段落、原文定位、权限与模型变化、试跑无写入、失败重试和取消。用 `build.ps1` 构建实际窗口和插件，在独立桌面分别运行 `tests/perf/knowledge14.py` 的常规和 `--evidence` 场景。真实外部服务的表现单列。

## 原生界面兼容性

- `runtime/gpui` 提供共享的 Rust 动态库。`tools/ui-rustc.rs` 在 UI 编译时为 GPUI、渲染进程和视图指定动态标准库。窗口测试同样使用这套编译选项。使用 `build.ps1` 生成完整版本或单独插件。避免在整个工作区设置 `prefer-dynamic`，控制器、沙箱任务和宿主需要能独立启动。
- 原生界面只用固定 C 入口启动，不传递 Rust 对象。视图内部链接的 Rust 符号受编译器、feature 和依赖锁影响。复用已发布 SDK，保留 Rust 版本、依赖锁、编译选项和 GPUI 文件 SHA-256。签名清单的 `runtime.abi` 由打包脚本生成，禁止手填摘要绕开兼容性检查。
- 不同 GPUI 构建不能直接互换。若打包报 SDK 不匹配，确认编译环境和锁文件。确需更换 SDK 时，发布独立版本的运行时、与其匹配的原生界面包和回退说明，复测原有插件。不要仅替换某一个 DLL。
- 功能迭代与性能测量分开。将两份 ZIP 分别解压，按下方命令交替测试。先停止编译和其他占用测试硬件的负载。

## 公共组件和性能验证

- 两种界面接入都使用 [窗口 SDK](runtime/dock.rs) 中的 `options`、`register`、`activate`、`shortcut`。初始化、键盘冲突处理、窗口最小尺寸和收回逻辑保持统一。插件仍决定控件、状态与业务，不能在 SDK 里判断插件 ID。
- 窗口激活、标签切换和输入需要真实窗口复测。保留旧版 ZIP，使用上个发行包与当前发行包各自的宿主和完整运行时。安装与校验不得仅依赖时间戳。每次解析都校验版本和兼容性，只有持有签名文件和全部被验证文件的只读锁、目录内容仍匹配时才可复用验签结果。
- 业务服务按需加载。耗时工作移出主线程后，还应测量后台服务可响应、第一次实际使用和再次使用的耗时。闲置释放只允许处理可重建的计算资源，不能清空编辑缓冲区、撤回已授予的权限、丢弃待审核数据或打断正在进行的任务。
- 分段计时仅在独立临时配置中显式开启，日志只能包含时间和固定阶段名。不要在成品默认开启。真实负载对比关闭诊断日志，保留各轮数据、慢样本和测试限制。

## 开发命令

从仓库根目录运行。需要 Windows x64、MSVC C++ 构建工具、带 `fxc.exe` 的 Windows SDK、Rust MSVC、PowerShell 7.2 以上。窗口测试使用 Python 3，截图额外需要 Pillow。Rust 工具链以 [rust-toolchain.toml](rust-toolchain.toml) 为准。

```powershell
# 完整发行构建，自动准备签名、公钥和测试
./build.ps1 -UpgradeSample

# 按需单独构建
./build.ps1 -Plugin host
./build.ps1 -Plugin runtime
./build.ps1 -Plugin dev-toys
./build.ps1 -Plugin file-workspace
./build.ps1 -Plugin knowledge-base
./build.ps1 -Plugin markdown-editor
./build.ps1 -Plugin settings
./build.ps1 -Plugin video-downloader
./build.ps1 -Plugin samba-manager
./build.ps1 -Plugin time-album
./build.ps1 -Plugin object-storage -OutputDirectory build/check-ui
```

`-OutputDirectory` 只改变发行文件的落盘位置，默认仍为 `dist`。正式版从 `release-version.txt` 读取宿主版本。更新插件版本时，同步核对宿主随包升级表、清单和独立回滚测试。

`CARGO_TARGET_DIR` 控制业务工作区输出，`DJ_HOST_TARGET` 控制宿主输出。增量构建不会重新生成完整 ZIP。可用 `-SkipTests` 缩短开发时的编译周期，不能据此声称完成发行验证。

2.0.5 的打包、在线升级与安装向导验收见 [本版记录](tests/reports/2.0.5.md)。2.0.4 的打包、升级和修复验收见 [2.0.4 记录](tests/reports/2.0.4.md)。2.0.3 的 Samba、组件安装与插件重试见 [2.0.3 记录](tests/reports/2.0.3.md)。在线版与完整离线版首发回归见 [2.0.2 记录](tests/reports/2.0.2.md)，相册与界面修复见 [2.0.1 记录](tests/reports/2.0.1.md)，历史正式版验收步骤见 [2.0.0 记录](tests/reports/2.0.0.md)。相册实测按 [样图说明](tests/reports/S14-R4.md) 准备公开样本，将两份人脸 ONNX 权重放在 `build/retrieval/face`，也可用 `--face-models` 指向外部权重目录。仅在执行可选的 1.x 对比基准 `compare_local_text_read` 时，需要将 `DJ_V1_REFERENCE` 设为单独检出的 1.x 工程绝对路径。

### 在线插件发行

使用 Python 3.11+ 和同一套发行密钥。宿主与运行时的版本、ABI 和签名规则见 [ADR 004](ARCHITECTURE.md#adr-004--通过-github-releases-按需安装插件)。密钥留在本机构建目录。使用新的输出目录，保留上个版本和它的签名附件。

```powershell
# 首次同时构建离线版、在线版、两个安装程序和独立附件
./build.ps1 -Online -Installer -OutputDirectory build/release-2.0.4
# 后续仅更新一个插件时，先递增它的 app.json 版本。下例更新时光相册。
./build.ps1 -Plugin time-album -OutputDirectory build/album-update
$package = (Get-ChildItem build/album-update/2.0.4-Packages/time-album-*.djn -File).FullName
py -3 -B tools/plugin_release.py --previous build/previous --package $package --tag plugins-album-next --output build/album-update
```

- 单插件更新前，从已发布的最新 Release 取得 `plugins.json` 和 `plugins.sig` 放入 `build/previous`。工具验签、检查版本与 ABI，生成新目录和变化的 ZIP。未变化的插件仍指向原标签，不要删除这些历史附件。完整构建可传 `-PreviousCatalog` 和唯一 `-PluginTag`。默认最低宿主版本为本版。在旧宿主验证兼容性后可用 `-PluginMinHost` 指定新插件的最低版本。增量测试时将旧标签的发行附件保留在新标签的同级目录。同版本内容不同或未提高目录序号时停止发行。
- 若已有同一密钥的全套签名包，允许 `-Online -ReusePackages <目录>` 复用指定版本。构建器检查签名、清单与运行时，开发者应核对构建来源，确保代码变化的插件已单独重新构建。不可与 `-UpgradeSample` 混用。
- 新建或使用公开的 `newbee7955/djtools-plugins` 仓库并初始化默认分支。每次用新的稳定 Release 标签，上传 `plugin-releases/<tag>/` 内的文件作为草稿附件。不要打成一份总 ZIP。客户端不含令牌，读取 `releases/latest/download/plugins.json`、同目录签名及按标签指定的单插件 ZIP。
- 发布前按签名机器打印的 `Release confirmation` 核对附件。可用 `py -3 -B tools/confirm_plugins.py <tag> <确认摘要> --check <附件目录>` 离线检查。该值为原始目录与签名字节拼接后的 SHA-256。审核通过后将草稿标记为最新的正式 Release。
- 可选的 [GitHub Actions 工作流](.github/workflows/plugin-release.yml)只在默认分支手动触发。代码仓库的 `plugin-release` 环境使用仅授权插件仓库内容读写的 `DJ_PLUGIN_RELEASE_TOKEN`。输入草稿标签、本地确认摘要、上次最新标签（首次留空）。自动核对草稿、旧目录、附件集合和摘要，再转正。无需向 GitHub 提供签名私钥。修复错误版本时递增目录序号和插件版本，用户可先在本机回滚。不要覆盖同标签附件。
- 在线版支持 `--sync-plugins`、`--list-online`、`--install-online <id>`。批处理的 `--init` 不联网。网络代理沿用当前配置。需要镜像时通过进程环境变量 `DOUJIAO_PLUGIN_SOURCE` 设置 HTTPS Release 根地址，目录结构、签名不变。仅 `127.0.0.1` 可用 HTTP 测试。
- 对新解压程序运行 `py -3 -B tests/perf/online.py <在线宿主> <附件目录> --full <离线宿主> --older <旧版开发者工具.djn> --all-plugins --screens <截图目录>`。增量回归用 `py -3 -B tests/perf/plugin_feed.py <在线宿主> <附件目录> <当前签名包目录> <旧版开发者工具.djn>`，模拟 GitHub 发布，实测新目录下载、升级和回滚。

### 主程序官方在线发行

主程序官方更新清单（`release.json` / `release.sig`）使用独立签名域 `DOUJIAO2-HOST-RELEASE-v1\0`，设计边界见 [ADR 005](ARCHITECTURE.md#adr-005--主程序官方在线升级与交接边界)。本地构建出 4 个官方产物（在线/离线 ZIP 与在线/离线 Setup）后，使用以下命令在本机生成并校验签名清单（不会上传私钥或联网发布）：

```powershell
# 生成并签名 release.json / release.sig，输出 Release confirmation 摘要
py -3 -B tools/host_release.py --dist build/release-next --tag v2.0.5 --notes build/notes.txt --previous build/previous-host --output build/host-next

# 离线复核本地草稿附件与确认摘要
py -3 -B tools/confirm_host_release.py v2.0.5 <确认摘要> --check build/host-next/host-releases/v2.0.5
```

- `dj-pack.exe` 新增 `--host-release <release.json> <release.sig>` 与 `--verify-host-release <release.json> <release.sig>`。上一版目录须包含已验签的 `release.json` 与 `release.sig`，新版本与 `generation` 必须递增。
- [GitHub Actions 工作流](.github/workflows/host-release.yml)仅在默认分支手动触发，使用 `host-release` 环境与 `GITHUB_TOKEN` 调用 `tools/confirm_host_release.py --publish-draft` 核对草稿全部 6 个附件（4 个产物 + 清单 + 签名）与确认摘要后再转正。无需向 GitHub 上传签名私钥。
- 回归与镜像测试可通过环境变量 `DOUJIAO_HOST_SOURCE` 覆盖官方源（`https://github.com/newbee7955/djtoolsv2/releases`）。仅接受 HTTPS 或 `http://127.0.0.1` 回环地址，拒绝凭据、query 与 fragment。

### Windows 安装包

在 Windows x64 使用 Python 3.11 以上与 Inno Setup 6.4 以上。将 `ISCC.exe` 放在 PATH 或设置环境变量 `ISCC`。完整离线构建可选 `./build.ps1 -Installer`，在线版和离线版可用 `./build.ps1 -Online -Installer` 一起生成，生成 ZIP 后再生成 Setup 和校验文件。构建器会调用 `tools/installer/brand.py`（仅 Python 标准库）按 100%/150%/200% DPI 动态生成向导品牌 BMP。安装版不接收单插件或仅暂存构建。保留历史包，发行前更新构建修订号和输出名称。

对已发布的 ZIP 可单独运行以下命令。先给 `$trustedZipSha256` 赋值。摘要必须来自独立的可信发布记录。不要将工作区中其他插件的未发布修改合入同一修订版。

```powershell
python -X utf8 -B tools/installer/build.py dist/Doujiao2-2.0.4-win-x64.zip --sha256 $trustedZipSha256
```

该命令不会覆盖同名安装程序。需要重复验证时用 `--output` 指定新的测试目录。发行前按[安装版验收记录](tests/reports/S14-R4-Setup.md)验证用户级安装、升级、占用保护、快捷方式、同版修复和卸载。安装程序的 Windows 代码签名与包内 Ed25519 验签分别记录。

如果测试机保留真实安装，可用 `python -B tests/installer_isolated.py $zip --sha256 $trustedZipSha256 --previous $oldZip --previous-sha256 $oldSha256`。测试同版本两种安装程序互换时，给在线版验收命令追加 `--switch-zip $offlineZip --switch-sha256 $offlineSha256`。加上 `--screens build/wizard-check` 可在独立桌面检查中文向导。测试只改临时安装程序的标识、名称和默认目录，沿用签名载荷，使用独立卸载登记和快捷方式。用 `python -B tests/perf/stable_upgrade.py $previousCore $core` 单独验证配置升级、保留停用与卸载状态及主动回滚。

### 选择构建范围

- 只修改应用设置界面或控制器时，用 `./build.ps1 -Plugin settings` 生成独立插件包。这个命令不会生成新的 `dj-services.exe`。
- 修改 `dj-profile` 时重新构建受影响的调用方。公共库编入各个程序，替换设置包不会更新其他插件已编入的代码。修改公共服务、宿主或发行文件后，用 `./build.ps1` 构建完整包。需要独立升级测试包时追加 `-UpgradeSample`。
- 完整包包含 `dj-core.exe`、`dj-services.exe`、共享运行时、十六个基础包和发行资料。`SHA256SUMS.txt` 与 `SHA256SUMS.sig` 由构建脚本生成。不要手工替换其中一个程序或仅刷新摘要。安装主程序更新时必须核验发布密钥、版本和全部成员。
- 单插件构建仅编译 `dj-gpui` 和 `dj-plugin-window`，跳过冗余的 `dj-ui` 编译（仅 `-Plugin all/runtime` 传入 `-IncludeRenderer` 构建 `dj-ui.exe`）；UI 继续使用默认 `target/` 以保持 `dj_gpui_v1.dll` 的 ABI 哈希与已发布运行时一致。

## 验证矩阵

| 改动 | 应执行的检查 |
| --- | --- |
| 全部代码 | 检查变更范围、格式、相关单元测试和回归用例。保留失败原因和未验证项。 |
| 宿主与窗口 | `tests/native-split.ps1`、独立宿主测试、真实便携包激活、`tests/perf/tabs.py`。检查单实例、标签复用、切换、弹出、收回、关闭、托盘和退出。 |
| 控制器、服务和控件 | 业务工作区测试及实际出包 feature 测试。覆盖协议异常、状态保留、文件跳转、目标缺失和失败恢复。 |
| 系统插件与旧版迁移 | [portable.ps1](tests/portable.ps1)、[compat.py](tests/perf/compat.py) 验证停用和卸载请求被拒绝、旧版设置恢复、普通插件状态及主动回滚。另检查插件中心不显示系统插件的停用和卸载按钮。 |
| 界面规范与交互 | `python -B tests/ui-contract.py`、`./tests/native-split.ps1`、[界面回归清单](docs/UI.md#交付检查) 和隔离桌面的 rail12、workspace12、theme12、snipping12。 |
| 配置与主题 | `cargo test --locked -p dj-profile`、[services.py](tests/perf/services.py)、[theme12.py](tests/perf/theme12.py) 验证字段兼容、配置隔离、无关模型配置损坏、主题同步。 |
| 公共服务与权限 | [激活测试](native/tests/activation.rs) 和 [services.py](tests/perf/services.py) 检查单实例、未开设置时连接、重复连接、关闭设置后服务进程 ID 不变。授权变更另测关窗与断连后原授权被拒绝，重连需重新授权。 |
| 主程序与公共服务更新 | [archive.py](tests/perf/archive.py)、[update.py](tests/perf/update.py)、[installer_isolated.py](tests/installer_isolated.py) 验证 `release.json`/`release.sig` 签名域分离与篡改拒绝、回环 `DOUJIAO_HOST_SOURCE` 302 跳转、便携版 `--apply-portable` 原位替换与非受管文件保留、模拟中途失败自动回滚、正常退出交接，以及安装版品牌资源与可选 `--check-handover`（需 `ISCC.exe`）的 `--apply-setup` 交接。 |
| 插件签名、安装和更新 | `tests/portable.ps1`、真实新版本与回滚、损坏包拒绝、同伴进程不变、独立卸载和重装。 |
| 配置与发行 | 新目录解压，核对 ZIP 文件清单和 SHA-256。用解压副本执行隔离、窗口和升级验证。手工复核输入法、多显示器 DPI、键盘与长时间运行。 |

```powershell
# 直接运行 Rust 检查前，准备与发行构建一致的公钥
$env:DJ_VERIFY_KEY = (cargo run --release --locked -q -p xtask -- public-key).Trim()
cargo fmt --manifest-path native/Cargo.toml --check
cargo fmt --all --check
./tests/native-split.ps1
cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host
# 日常开发与单测走 dev profile（已开启 incremental 并对第三方依赖启用 opt-level = 2），无需 --release
cargo test --locked -p dj-profile
python -B tests/ui-contract.py
./tests/native-split.ps1
# 完整测试由 build.ps1 调用。非界面工作区可单独验证
cargo test --release --locked --workspace --exclude dj-gpui --exclude dj-ui --exclude dj-plugin-window
ruff check --no-cache tests/perf
ruff format --check --no-cache tests/perf

# 以下示例使用默认输出目录及 -UpgradeSample 构建的签名包。解压目标须不存在。
py -3 -B tests/perf/archive.py dist ./build/验收解压 --stable --base-only
$base = (Resolve-Path './build/验收解压/Doujiao2-2.0.4').Path
$env:DJ_PORTABLE_FIXTURE = Join-Path $base 'dj-core.exe'
$samples = (Resolve-Path './dist/2.0.4-Packages').Path
./tests/portable.ps1 -Base $base -Packages $samples
py -3 -B tests/perf/isolation.py $env:DJ_PORTABLE_FIXTURE
cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host --test activation -- --ignored
py -3 -B tests/perf/services.py $env:DJ_PORTABLE_FIXTURE
py -3 -B tests/perf/theme12.py $env:DJ_PORTABLE_FIXTURE - ./build/screens12/appearance
py -3 -B tests/perf/redesign.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/redesign
py -3 -B tests/perf/center14.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/center
py -3 -B tests/perf/views15.py $env:DJ_PORTABLE_FIXTURE ./build/screens12/all-views

# 插件窗口、跨插件调用和升级回滚
py -3 -B tests/perf/tabs.py $env:DJ_PORTABLE_FIXTURE $samples ./build/screens12/tabs
py -3 -B tests/perf/rich.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/knowledge
py -3 -B tests/perf/album.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/album
py -3 -B tests/perf/plugins12.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/new-plugins
py -3 -B tests/perf/editor.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/editor
py -3 -B tests/perf/editor.py $env:DJ_PORTABLE_FIXTURE --screens ./build/screens12/editor-upgrade $samples

# 在构建机生成临时签名测试包，使用同一公钥对应的本机构建密钥
py -3 -B tests/perf/update.py $env:DJ_PORTABLE_FIXTURE ./target/host/release/dj-pack.exe ./build/local.key

# 升级与回滚测试可使用 Preview 9 到 Preview 11 的原始副本
$before = (Resolve-Path './前版解压目录/Doujiao2-Preview11/dj-core.exe').Path
py -3 -B tests/perf/compat.py $before $env:DJ_PORTABLE_FIXTURE
py -3 -B tests/perf/idle_services.py $before $env:DJ_PORTABLE_FIXTURE
```

- 以上命令按改动范围选用。`archive.py` 同时核对源码中的 README 与 ZIP 内的副本。`update.py` 在临时目录模拟更新，不需要在线发布。自定义输出路径时同步调整宿主、打包器和样本目录。
- 窗口脚本使用隔离 Windows 桌面。点击位置和画面断言按 96 DPI 设计，其他缩放比例需单独复核。`services.py` 的连接检查不替代实际授权与撤权测试。
- [idle_services.py](tests/perf/idle_services.py) 分别统计宿主、后台进程和整个测试进程组的空闲内存。保留两版原始包、工具链、进程范围和采样条件。仅凭空闲占用无法判断启动和交互速度。旧版 `idle.py`、`paired.py`、`sidebar.py` 和 `compare.py` 的流程见[历史测量](tests/reports/S9-performance.md)，涉及常驻设置进程、界面坐标或旧版本枚举的假设需要重新核对。
- 修改架构与协议时同步 [开发入口](AGENTS.md)、[架构说明](ARCHITECTURE.md) 和本规范。用户操作变化同步 [使用说明](README.md)。把实际执行的检查和未验证项写入相应版本的验收报告，保留历史记录。

## R3 的菜单与窗口回归

- 行操作复用 [公共行菜单](docs/UI.md#行操作和独立窗口)。运行 `tests/perf/editor15.py`、`samba13.py` 和 `assist282.py`，核对两个菜单入口、子操作取消与共享权限边界。使用新解压包和独立临时配置。
- 时光相册的[视频检索回归](tests/perf/album_video.py)使用独立桌面、临时配置和合成视频。运行 `python -B tests/perf/album_video.py <旧版完整包中的 dj-core.exe> --media <FFmpeg 实际路径> --upgrade <新版签名插件> --screens <新目录>` 验证旧库第 221 帧和点击播放。另用新目录追加 `--extract` 验证重新抽帧、回车搜索和播放。追加 `--assets <R4 公开测试资源目录>` 验证没有文字提示的语义检索与播放。用 `--baseline` 替换 `--upgrade <新版签名插件>` 可复现 2.10.1 的漏检。详见[时光相册 2.10.2 回归记录](tests/reports/time-album-2.10.2.md)。
- 远程桌面使用 [签名插件回环测试](tests/perf/assist_desktop.py) 检查全屏、退出、工具栏、实际解码分辨率与断线恢复。测试伙伴须使用启用 `assist` 的服务单测程序，专用合成画面仅在测试构建中可用。受控端使用 `assist282.py --paired --hide --expire` 验证顶部共享条、权限、超时和停止。准备与测量范围见 [远程协助 2.10.2 验收记录](tests/reports/remote-assist-2.10.2.md)。
- Windows 桌面硬件视频在独立的 `dj-assist-video` 包内实现，仅远程协助控制器的 `assist` 特性引用它。使用 `cargo test --release --locked -p dj-assist-video -- --include-ignored --nocapture` 测试两种硬件格式。用 `desktop_rtp_hardware_loopback` 核对动态合成画面和会话内回退。签名窗口回归分别传入 `--codec H264 --fps 60`、`--codec H265 --fps 60` 和旧测试伙伴的 `--legacy-peer`。只允许在授权屏幕上测试真实采集。发送端计数、接收端更新计数、窗口抽样和物理显示器刷新须分开报告。见 [远程协助 2.10.3 回归记录](tests/reports/remote-assist-2.10.3.md)。
- `tests/perf/views15.py` 检查全部插件常规与窄窗、已打开标签实时切换主题，逐张检查截图。回归步骤和未覆盖项目见 [R3 记录](tests/reports/S14-R3.md)。保留 [R2 记录](tests/reports/S14.md) 的原始性能数据。

## Preview 14 的增量验收

- 后续新增与迁移的列表均按 [UI 规范](docs/UI.md#列表与后台资源) 实现自动续载。禁止引入手动翻页、点击加载更多或无界解码缓存。保留文档内定位、时间轴定位和媒体切换。API 2 使用 RowCursor，API 3 复用 kit::more。新增图片类资源须明确预算、过期任务取消、隐藏释放与返回恢复。
- 所有权仍由各插件控制器管理。休眠不得丢弃未保存状态、停止工作任务或关闭独立窗口。保留旧发行包，用 [实测脚本](tests/perf/memory14.py) 在临时配置、同一台机器和相同合成数据下交替测试。报告专用工作集、私有提交、进程、CPU、峰值和响应延迟。禁止通过清空工作集改善测量数字。媒体视图另用 `tests/perf/idle14.py` 的 `--cycles 3` 模式验证第一张可辨认画面，分开记录窗口响应和图片出现时间。
- 在 [中心与文件工作区](tests/perf/center14.py)、[知识库](tests/perf/knowledge14.py)、[历史与图库](tests/perf/lists14.py)、[相册](tests/perf/album.py) 和 [媒体恢复](tests/perf/idle14.py) 中检查首批、末批、跨批选中、搜索、切换与恢复。不可用真实用户数据。

- 按插件分别构建 assist、analyzer、storage、recorder、album 与 samba。保持 Win32 依赖边界，运行 tests/native-split.ps1 和 tests/ui-contract.py。界面与跨窗口操作遵循 [公共组件规范](docs/UI.md)。
- 网络和帐号使用回环或有明确授权的测试端。覆盖未授权、撤销、断线、取消、重启和切换目标。相册与云存储用独立库和测试桶，报告中区分合成输入与真实环境。
- 运行 [七个变更插件的桌面回归](tests/perf/plugins13.py)。宿主随包升级的版本判断须覆盖各插件实际的基础版本与次级更新。复验时至少覆盖前一完整包和上一批插件所用的版本。完整发行校验用 `python -B tests/perf/archive.py dist build/verify14r3 --r3 --base-only`，目标解压目录须为新目录。保持上一个已发包不变，用 tests/perf/compat.py 检查更新、卸载、停用和回滚。结果记入 [S14 R3](tests/reports/S14-R3.md)。
- 安卓来访同时验证签名、配对、手动确认与独立提示窗的多次打开。隐藏主窗口时点击拒绝、等待超时、再允许查看，确认提示栏先出现且关闭后能再次来访。媒体与协议分开测试，模拟手机不代替真机。
- Samba 缩略图须用签名包通过应用启动流程。测试网格和列表、滚动与搜索、空目录、断开清理、FFmpeg 缺失和短片。应用设置分组收起仍需显示当前页，录制工作台切换 GIF 后不显示音频，返回 MP4 时恢复选择。
- `release-version.txt` 是宿主与完整包的版本来源。新版宿主设置 `DOUJIAO_HOST_VERSION`，独立安装到旧宿主时从配套 version.txt 读取。配置页、在线和离线更新判断与完整包版本一致。

## R4 人物和搜图回归

- 保持人脸与搜图模型目录和摘要兼容。改动特征格式或分组规则时独立升级版本，测试旧库自动整理、手动关联与排除、同图互斥、快照恢复和并发编辑。严禁用真实用户数据回归。
- 正式版完整包校验用 `python -B tests/perf/archive.py dist build/verify-stable --stable --base-only`，解压到新目录。在独立桌面运行 [相册回归](tests/perf/album_r4.py) 的旧库和公开照片两种场景。还要验证实际推理、取消续建、首条命中、旧结果丢弃和空闲内存释放。准备步骤和限制见 [R4 记录](tests/reports/S14-R4.md)。
