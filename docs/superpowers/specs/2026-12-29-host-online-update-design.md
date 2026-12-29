# 豆角 2.0 主程序官方在线升级设计规范

- **日期**：2026-12-29
- **状态**：待评审（仅设计文档，不含实现代码）
- **基线版本**：豆角 `2.0.4`（[release-version.txt](../../../release-version.txt)）
- **涉及模块**：`native/`、`plugins/runtime-service/`、`plugins/settings/`、`crates/studio/`、`tools/`、`.github/workflows/`、`tests/`

## 1. 目标与边界

### 1.1 目标

为豆角 2.x 主程序（轻量宿主 `dj-core.exe`、公共服务 `dj-services.exe`、共享运行时 `runtime/<ver>/` 及完整离线版随包插件）提供开箱即用的官方 GitHub Releases 签名源在线升级能力：

1. **官方签名源**：内置主仓库 Releases 清单源，支持环境变量覆盖用于镜像与本地回环回归，不信任未签名 API 或普通 JSON。
2. **安装版原位升级（自动进度条）**：自动下载并验签对应 `Setup.exe`，经独立交接进程安全退出后以 `/SILENT /SP- /NORESTART` 自动展示中文进度条完成原位升级，并保留原 `--profile` 重启。
3. **便携版原位替换（失败自动回滚）**：自动下载并验签对应便携包 `.zip`，仅按已验签清单原子切换受管文件，保留原目录路径、开机自启、知识库右键菜单与用户快捷方式；任一步失败立即逆向回滚并恢复旧版。
4. **轻量提醒与界面精简**：在线版默认静默检查、完整离线版默认仅手动；主窗口左下角“应用设置”旁显示轻量强调色圆点提醒；**精简移除自定义更新源（手动 HTTPS `.json` feed）UI 与新建配置路径**，仅保留旧配置与旧备份的反序列化兼容。

### 1.2 非目标与硬性约束

- 严守 [ARCHITECTURE.md](../../../ARCHITECTURE.md) 的 ADR 001–004：Win32 宿主 `dj-core.exe` 保持轻量，**绝不引入** HTTP、代理、ZIP 解压、GPUI 或 `dj-profile` 依赖。
- **不引入新的常驻进程或独立 `.exe`**：复用 `dj-native`、`dj-services.exe`、应用设置控制器和暂存/复制的签名 `dj-core.exe`。
- **零强杀原则**：绝不强杀正在运行的插件、未保存文档或共用同一程序目录的其他配置实例。
- **私钥隔离**：签名私钥仅留在本地发行构建机，绝不上传至 GitHub Actions 或客户端。
- 界面与提醒严格遵守 [UI 与交互规范](../../UI.md)，所有颜色与状态复用 `dj-visual` 语义色。
- 本文档范围仅限主程序更新流程设计，不改动插件中心的独立插件更新协议与 1.x 隔离原则。

---

## 2. 架构决策与分层归属（拟新增 ADR 005）

### 2.1 方案对比

| 方案 | 核心做法 | 优点 | 缺点 / 风险 | 结论 |
| --- | --- | --- | --- | --- |
| **方案 A：复用现有进程边界** | 清单验签放 `dj-native`；检查/下载复用 `plugins/runtime-service`；退出交接与原位替换由暂存/复制的签名 `dj-core.exe` 执行 | 零新增二进制；严格遵守 ADR 001/002/004；复用 `download.rs` 的 302 CDN 白名单、断点续传与既有优雅退出机制 | `dj-core.exe` 需增加 3 个内部交接子命令与极简 Win32 进度窗 | **采纳** |
| 方案 B：新增独立 `dj-updater.exe` | 独立可执行文件负责联网、下载、验签与替换 | 更新逻辑物理集中在单一文件 | 额外随包分发一份重复链接 TLS/HTTP/ZIP/Ed25519 的程序，增加签名面与布局断言维护成本 | 弃用 |
| 方案 C：宿主内嵌联网与解压 | 由 `dj-core.exe` 直接拉清单、下载并自更新 | 少一层跨进程交接 | 违反 ADR 001/004（宿主严禁引入 HTTP、代理和解压依赖） | 弃用 |

### 2.2 模块职责划分

| 路径 | 状态 | 职责与依赖边界 |
| --- | --- | --- |
| `native/src/host_release.rs` | 新增 | 隶属 `dj-native`。定义 `HostRelease` / `HostArtifact`、Ed25519 独立用途验签、`generation` 防回滚校验、缓存读写、运行形态判定（`Online`/`Offline` × `Setup`/`Portable`）。零网络、零解压依赖。 |
| [native/src/bin/dj-pack.rs](../../../native/src/bin/dj-pack.rs) | 改动 | 新增 `--host-release` 与 `--verify-host-release` 子命令，供本地发布脚本签名与验签 `release.json` / `release.sig`。 |
| [native/src/bin/dj-core.rs](../../../native/src/bin/dj-core.rs)、`native/src/updater.rs`、`native/src/update_ui.rs` | 改动 / 新增 | 新增内部交接子命令 `--apply-setup`、`--apply-portable`、`--cleanup-update`。`updater.rs` 负责受管文件原子切换、回滚与占用探测；`update_ui.rs` 提供读取 `dj-visual` 语义色的极简 Win32 原生进度/状态窗（仅 GDI + CommonControls，零 GPUI/HTTP 依赖）。 |
| [native/src/center.rs](../../../native/src/center.rs)、[native/src/rail.rs](../../../native/src/rail.rs)、[native/src/rail/draw.rs](../../../native/src/rail/draw.rs)、[native/src/rail/view.rs](../../../native/src/rail/view.rs) | 改动 | 新增轻量消息 `HOST_UPDATE = WM_APP + 16`（`wparam = 1/0`），在侧栏维护 `host_update: bool`：展开态在“应用设置”行内绘制不与 `Status::Open` 冲突的 `"更新"` 胶囊徽标，折叠态在图标右上角绘制带底色描边的强调色圆点。不弹窗、不抢焦点、不读业务配置。 |
| `plugins/runtime-service/src/prefs/host_update.rs` | 新增 | 主程序在线更新核心服务：拉取并校验签名清单、302 GitHub CDN 白名单、`Range` 断点续传、短暂网络错误 2 次自动重试、`persist_partial` 锁冲突退避、缓存管理与启动检查入口。 |
| [plugins/runtime-service/src/services.rs](../../../plugins/runtime-service/src/services.rs) | 改动 | 在启动后异步延迟调用 `host_update` 静默检查；若存在更高且匹配本机形态的版本，通过 `PostMessageW(..., WM_APP + 16, 1, 0)` 通知宿主（否则发送 `0`）。 |
| [plugins/runtime-service/src/prefs/package.rs](../../../plugins/runtime-service/src/prefs/package.rs)、[transfer.rs](../../../plugins/runtime-service/src/prefs/transfer.rs)、[platform.rs](../../../plugins/runtime-service/src/prefs/platform.rs)、[prefs.rs](../../../plugins/runtime-service/src/prefs.rs) | 改动 | 便携包校验与暂存改为支持同卷 `.dj-update-stage-<rand>` 原位切换准备；安装版校验 `Setup.exe` 并复制签名 `dj-core.exe` 至 `handover/` 发起交接；移除新建自定义 `feed` 的业务逻辑，保留旧配置/备份字段读取兼容。 |
| [crates/studio/src/prefs.rs](../../../crates/studio/src/prefs.rs) | 改动 | 调整应用设置与控制器间的更新操作枚举与视图模型（运行形态、官方更新状态、更新说明、下载进度、取消与触发升级）。 |
| [plugins/settings/ui/prefs.rs](../../../plugins/settings/ui/prefs.rs)、[plugins/settings/ui/mod.rs](../../../plugins/settings/ui/mod.rs) | 改动 | 重构“版本与更新”页（`kit::page_container(780.)` 三卡布局、单主按钮状态机、页内进度条、开关与折叠离线卡），完全移除自定义更新源 UI；在设置导航树「系统与数据 → 版本与更新」及其折叠组头联动显示强调色圆点。 |
| `tools/installer/brand.py`、[tools/installer/build.py](../../../tools/installer/build.py)、[tools/installer/setup.iss](../../../tools/installer/setup.iss)、[tools/installer/zh-CN.isl](../../../tools/installer/zh-CN.isl) | 新增 / 改动 | `brand.py` 仅用 Python 标准库解码 [doujiao.ico](../../../native/resources/doujiao.ico) 内置 PNG 帧，在构建临时目录生成 100%/150%/200% 多 DPI 豆角绿品牌 BMP；`setup.iss` / `zh-CN.isl` 配置字体字号、升级跳页（`ShouldSkipPage`）与 `/SILENT` 自动进度条样式。 |
| `tools/host_release.py` | 新增 | 校验 `build.ps1 -Online -Installer` 产出的 4 个发行附件，生成并签名 `release.json`、`release.sig`，校验 `previous` 的版本与 `generation` 递增，输出 `Release confirmation`。 |
| `tools/confirm_host_release.py`、`.github/workflows/host-release.yml` | 新增 | 复刻 [plugin-release.yml](../../../.github/workflows/plugin-release.yml) 审核模型：手动触发、离线核对确认摘要与草稿 Release 附件集合后转正为最新 Release。 |

---

## 3. 官方签名清单与安全模型

### 3.1 发布源与环境变量

- **默认官方源**：`https://github.com/newbee7955/djtoolsv2/releases`
  - 清单路径：`{origin}/latest/download/release.json`
  - 签名路径：`{origin}/latest/download/release.sig`
  - 附件路径：`{origin}/download/{tag}/{file}`（客户端按固定模板拼接，绝不接受清单内任意 URL）
- **镜像与测试覆盖**：支持进程环境变量 `DOUJIAO_HOST_SOURCE` 覆盖根地址，与 `DOUJIAO_PLUGIN_SOURCE` 对称。校验规则：
  - 总长度不超过 `2048` 字节；
  - 必须无 `username`、`password`、`query`、`fragment`；
  - 协议必须为 `https`，仅当主机精确为 `127.0.0.1` 时允许 `http`（用于本地回环回归）。

### 3.2 Ed25519 域分离与 JSON Schema

- **签名用途标识**：`b"DOUJIAO2-HOST-RELEASE-v1\0"`，与插件目录签名（`DOUJIAO2-PLUGIN-INDEX-v1\0`）和包内发行清单签名（`DJ-PORTABLE-RELEASE-v1\0`）严格隔离。
- **大小上限**：`release.json` 上限 `64 KiB`（`65536` 字节），`release.sig` 固定 `64` 字节。
- **签名必要原因**：当前 `Setup.exe` 未加 Windows Authenticode 签名（见 [README.md](../../../README.md)），因此客户端必须由独立签名的 `release.json` 绑定 `Setup.exe` 与 `.zip` 的精确 `size` 和 `sha256`。

清单使用 `#[serde(deny_unknown_fields, rename_all = "camelCase")]` 严格解析：

```json
{
  "schema": 1,
  "generation": 1766977200,
  "version": "2.0.5",
  "tag": "v2.0.5",
  "runtimeVersion": "2.2.2",
  "runtimeAbi": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "notes": "修复若干问题并完善在线升级体验。",
  "artifacts": {
    "onlineZip": {
      "file": "Doujiao2-2.0.5-Online-win-x64.zip",
      "size": 25165824,
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    },
    "offlineZip": {
      "file": "Doujiao2-2.0.5-win-x64.zip",
      "size": 201326592,
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    },
    "onlineSetup": {
      "file": "Doujiao2-2.0.5-Online-win-x64-Setup.exe",
      "size": 23068672,
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    },
    "offlineSetup": {
      "file": "Doujiao2-2.0.5-win-x64-Setup.exe",
      "size": 170917888,
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    }
  }
}
```

字段校验规则：

- `schema`：必须等于 `1`。
- `generation`：必须 `> 0`。接受新清单时沿用 `Catalog::accepts` 规则：仅接受 `next.generation > current.generation` 或内容完全一致的同序号清单，拒绝旧序号重放与同序号内容篡改。
- `version`：合法 `semver::Version` 且 `major == 2`，与本机版本比较时使用 `cmp_precedence`。
- `tag`：长度 `1..=100`，首字符为 ASCII 字母或数字，其余仅限 `[a-zA-Z0-9._-]`。
- `runtimeVersion`：合法 `semver::Version`。
- `runtimeAbi`：64 位小写十六进制字符串（对应当前共享运行时 `dj_gpui_v1.dll` SHA-256）。
- `notes`：纯文本中文更新说明，UTF-8 长度 `<= 2048` 字节，拒绝除 `\n` 外的控制字符。
- `artifacts`：四个条目均必填；`file` 仅允许单段安全文件名（含 `[a-zA-Z0-9._-]`，不含路径分隔符或 `..`），`onlineZip`/`offlineZip` 须以 `.zip` 结尾，`onlineSetup`/`offlineSetup` 须以 `.exe` 结尾；`size` 范围为 `1..=536870912`（512 MiB）；`sha256` 为 64 位小写十六进制。

### 3.3 下载安全与断点续传

复用 [download.rs](../../../plugins/runtime-service/src/bin/services/download.rs) 已验证的传输语义：

- **重定向白名单**：最多 6 跳，仅允许跳转到同源或以下三个 GitHub 官方附件域名（要求 HTTPS、默认端口、无凭据、无 fragment，不转发任何认证头）：
  - `release-assets.githubusercontent.com`
  - `objects.githubusercontent.com`
  - `github-releases.githubusercontent.com`
- **编码与范围校验**：拒绝非 `identity` 的 `Content-Encoding`；续传请求携带 `Range: bytes=<offset>-`，服务端返回 `200` 时从头重写，返回 `206` 时严格校验 `Content-Range` 精确等于 `bytes <offset>-<size-1>/<size>` 及 `Content-Length`。
- **自动重试**：仅对短暂网络故障（HTTP `408`/`429`/`5xx`、连接/读取超时、IO/DNS/代理瞬断）自动重试最多 **2 次**（退避 1s、3s）；签名、摘要、范围、404 等错误立即失败并提示原因。
- **Windows 文件占用退避**：分片落盘 `<sha256>.part` 复用 `persist_partial` 模式，遇到 `ERROR_ACCESS_DENIED (5)`、`ERROR_SHARING_VIOLATION (32)`、`ERROR_LOCK_VIOLATION (33)` 时短暂退避重试，避免因杀毒扫描触发重复下载。
- **本地缓存目录**：`%LOCALAPPDATA%\Doujiao2\profiles\<profile>\native-v1\host-update\`
  - `release.v1.json` 与 `release.v1.sig`：最近一次验签通过的清单与签名（每次读取重验签）；
  - `status.dat`：最近检查时间与结果摘要（供设置页启动展示）；
  - `<sha256>.part`：下载分片缓存；
  - `<file>`：校验通过的完整安装包/便携包（成功升级后清理）；
  - `handover/`：安装版交接期间临时复制的签名 `dj-core.exe`（重启后由 `--cleanup-update` 清理）。

---

## 4. 运行形态识别与默认检查策略

### 4.1 四象限运行形态自动匹配

由 `dj_native::host_release` 联合判定，决定检查后拉取的 artifact：

| 维度 | 判定规则 | 结果 |
| --- | --- | --- |
| 分发渠道 | 复用 [release.rs](../../../native/src/release.rs) 的 `dj_native::distribution(&base, &key)` | `Online` / `Offline` / `Standalone` |
| 安装形态 | 读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Doujiao2.Desktop_is1` 的 `InstallLocation`，仅当规范化路径**精确等于**当前宿主目录 `base`、且 `base\uninstall\unins*.exe` 存在、且 `base` 与 `base\uninstall` 均非符号链接或目录联接时判定为安装版 | `Setup` / `Portable` |

对应映射：

- `Online` + `Setup` → `onlineSetup`（在线安装版）
- `Offline` + `Setup` → `offlineSetup`（离线安装版）
- `Online` + `Portable` → `onlineZip`（在线便携版）
- `Offline` + `Portable` → `offlineZip`（离线便携版）
- `Standalone`（开发裸宿主）→ 不允许自动在线覆盖，仅在设置页显示“开发态宿主不支持在线更新”。

精确路径比对确保同一台机器并存“安装版”与“另一目录解压的便携版”时，两者互不误判、互不覆盖。

### 4.2 启动静默检查默认值

在设置中引入 `auto_host_update: Option<bool>`：

- `None`（未显式设置过）：**在线版默认 `true`**（启动后延迟异步仅拉取轻量 `release.json` + `release.sig`，不自动下载安装包）；**完整离线版默认 `false`**（默认不联网，仅手动检查或用户主动开启）。
- `Some(v)`：严格遵循用户显式开关。
- **备份安全边界**：从 `.dj2backup` 恢复时，不得把未开启自动检查的主机提升为开启（沿用现有授权不随备份自动提升的规则）。

### 4.3 共享运行时 ABI 变更提示

若目标版本的 `runtimeAbi` 与当前已安装 API 3 插件的 `runtime.abi` 不一致：

- **离线版**：随包已携带匹配新运行时的全部 16 个签名 `.djn`，直接按常规升级流程切换。
- **在线版**：升级确认弹窗中明确提示：“此版本包含共享运行时更新。重启后请保持联网，应用设置将自动更新，其余插件需在插件中心同步更新。”

---

## 5. 升级交接、自动进度条与回滚机制

### 5.1 公共安全前置条件

1. **优雅退出**：所有交接进程统一通过 `center::request_exit` 向目标配置的 `Doujiao2.Manager.<profile>` 发送退出请求，最多等待 `120` 秒（尊重未保存编辑器弹窗与用户取消）。超时或被拒绝时中止升级并保留原版本。
2. **多配置共享目录占用探测**：复用 [setup.iss](../../../tools/installer/setup.iss) 的写权限探测思想，在当前配置退出后检查程序目录内的 `dj-core.exe`、`dj-services.exe` 及 `runtime/*/{dj-ui.exe,dj_gpui_v1.dll}` 是否仍被其他进程占用。若发现占用（例如另一个 `--profile` 实例正在运行），交接进度窗暂停并提示：“检测到其他配置实例正在使用当前程序目录，请从系统托盘退出后点击‘重试’，或点击‘取消’退出升级。”绝不强杀任何进程。

### 5.2 安装版路径（签名 `Setup.exe` + 自动进度条）

```text
应用设置下载并校验 Setup.exe（size + release.sig 绑定 sha256）
  │ 用户点击「立即升级并重启」并确认
  ▼
1. 复制当前已验签 dj-core.exe 至 profile/native-v1/host-update/handover/dj-core.exe
   （脱离安装目录，避免锁定目标 dj-core.exe）
2. 拉起 handover/dj-core.exe --apply-setup <setup_path> <expected_sha256> <app_dir> --profile <profile>
3. 交接进程显示原生 Win32 轻量状态窗：
   - “正在等待豆角安全退出…”（等待旧宿主及 dj-services.exe 退出、检测目录无占用）
   - “正在核验安装包完整性…”（以只读共享句柄重算完整 SHA-256，匹配 <expected_sha256>）
4. 隐藏交接状态窗，启动：<setup_path> /SILENT /SP- /NORESTART
   （Inno Setup 自动显示原生中文进度条，无需人工点下一步，仍执行 DestinationProblem、HostBusy 与 RetireOldPackages）
5. 等待 Setup.exe 退出：
   - 退出码 == 0：直接拉起 <app_dir>\dj-core.exe --profile <profile> --cleanup-update <handover_dir>
     （绕开 setup.iss 中 [Run] 的 skipifsilent，且完整保留非 default 的 --profile）
   - 退出码 != 0：保留已下载的 Setup.exe 以便重试，弹窗报告退出码与原因，并重新拉起原目录 dj-core.exe（若文件仍完好）
6. 新宿主启动后等待 handover 进程退出，删除 handover/ 与已使用的缓存安装包
```

### 5.3 便携版路径（受管文件原位替换 + 原子回滚）

```text
应用设置下载并校验便携包 .zip（或用户在离线卡片选择本地 2.x .zip）
  │
  ▼
1. 前置校验：确认非安装版、目标目录非符号链接/目录联接、不在 Doujiao2\profiles 下；
   校验目标目录可写（若不可写如 Program Files，提示改用“另选新目录安装并切换”兜底）
2. 在目标目录同卷创建隐藏暂存目录 .dj-update-stage-<rand>；
   设置控制器在同一 ZIP 文件句柄内校验 SHA-256、SHA256SUMS.sig、版本号更高及全部受管文件哈希后解压
   （界面显示 0–80% 下载进度，80–99% 校验与准备进度）
3. 拉起暂存目录新版 dj-core.exe --apply-portable <target_dir> --profile <profile>
4. 新版暂存进程显示原生 Win32 轻量进度窗，请求旧宿主优雅退出（最多 120s），确认目标目录关键文件无占用
5. 受管文件原子切换（严禁枚举或删除非受管用户文件）：
   a. 验签并读取旧目录 SHA256SUMS.txt（含两个 sidecar）与暂存目录新版 SHA256SUMS.txt
   b. 在目标目录创建 .dj-rollback-<oldver>-<rand>，将旧受管文件逐个同卷 rename 移入回滚目录
      （若旧 runtime/<old_ver> 变空，移除空目录）
   c. 将暂存目录新版受管文件逐个同卷 rename 移入目标目录，最后移入新版 SHA256SUMS.txt 与 SHA256SUMS.sig 作为提交点
   d. 任一步失败 → 立即执行自动回滚：删除已移入的新文件、将 .dj-rollback-* 中已移出的旧文件按原相对路径全部移回、
      重验旧 SHA256SUMS.sig 完整、重新拉起原目录旧版 dj-core.exe --profile <profile> 并弹出中文错误详情
6. 切换成功后核验目标目录新 dj-core.exe 与 dj-services.exe 签名，拉起：
   <target_dir>\dj-core.exe --profile <profile> --cleanup-update <stage_dir> <rollback_dir>
7. 新宿主等待暂存进程退出后，自动清理 .dj-update-stage-* 与 .dj-rollback-*（清理失败仅记录状态，不影响启动）
```

**原位替换收益**：程序目录路径不变，已注册的开机自启项、知识库右键菜单和用户桌面/任务栏快捷方式全部无需重建或改指，不再产生 `Doujiao2-Update-*` 遗留目录。

**本地离线 ZIP 入口**：在便携版下复用上述原位替换能力；在安装版下禁用“安装并切换”ZIP 按钮，并提示使用在线更新或新版 `Setup.exe`。

---

## 6. 界面交互、视觉优化与向后兼容

### 6.1 安装向导样式与流程优化（Inno Setup 6.4+）

1. **零依赖多 DPI 品牌资产（`tools/installer/brand.py`）**：
   - 使用 Python 标准库（`struct`、`zlib`）解码 [native/resources/doujiao.ico](../../../native/resources/doujiao.ico) 内嵌的 16–256px PNG 帧，与豆角绿 `#147855` / 柔灰绿 `#F3F7F5` 品牌底色合成，在 [build.py](../../../tools/installer/build.py) 的临时工作目录动态输出 24 位 BMP（仓库不提交大体积二进制图）：
     - 侧图 `wizard-side-{100,150,200}.bmp`：`164×314`、`246×471`、`328×628`；
     - 顶标 `wizard-small-{100,150,200}.bmp`：`55×58`、`83×87`、`110×116`。
   - [setup.iss](../../../tools/installer/setup.iss) 配置 `WizardImageFile`、`WizardSmallImageFile` 多 DPI 列表及 `WizardSizePercent=112,110`；[zh-CN.isl](../../../tools/installer/zh-CN.isl) 调整为 `DialogFontSize=10`、`WelcomeFontSize=13`，改善中文可读性与留白比例。
2. **按场景智能裁剪向导步骤**：
   - **首次安装**：保留三步清晰流程（安装位置含版本形态/免管理员/数据隔离结构化说明 → 快捷方式 → 准备安装），保持与 [tests/perf/installer_ui.py](../../../tests/perf/installer_ui.py) 验收断言兼容。
   - **手动运行新版原位升级**（检测到 `GetPreviousData('InstalledDirectory', '') <> ''`）：通过 `ShouldSkipPage` 自动跳过 `wpSelectDir` 和 `wpSelectTasks`，直接进入精简的「准备升级」页，展示旧版 → 新版信息、沿用原目录与数据保留说明，按钮文案改为「升级(&I)」。
   - **在线自动更新（`/SILENT /SP- /NORESTART`）**：在 `InitializeWizard` 识别 `WizardSilent`，定制窗口标题为 `正在更新 豆角 2.0`，保留顶部品牌标与更清晰、宽幅的进度条与阶段文案。

### 6.2 应用设置 → 「版本与更新」页重构（GPUI + `kit.rs`）

整体采用 `kit::page_container(780.)` 居中限宽，遵守 [docs/UI.md](../../UI.md) 的浅色/黑色/深蓝/跟随系统四套主题与窄窗折行规范，替换原有 [prefs.rs](../../../plugins/settings/ui/prefs.rs) 中违反红线的 `accent` 叠 `selected` 的 `result()` 样式：

1. **主卡片「版本与在线更新」（Hero Card）**：
   - **头部**：豆角图标、`豆角 v{host_version}`、运行形态徽章（`BadgeTone::Neutral`，如 `在线安装版` / `离线便携版`）、更新状态徽章（`已是最新` `Success` / `有新版本` `Info` / `检查失败` `Danger`）。右侧**严格只保留 1 个 `Primary` 主按钮**，按状态机流转：
     - 空闲 / 最新 → `检查更新`
     - 发现新版 → `下载更新（XX.X MiB）`（已有断点分片时显示 `继续下载`）
     - 下载中 → 降为次级按钮 `取消下载`
     - 校验就绪 → `立即升级并重启`
     - 次要操作（「重新检查」「打开缓存目录」「丢弃缓存」）收入行尾 `kit::row_actions`（`⋯` 菜单）。
   - **动态中部状态区**：
     - 发现新版态：内嵌 `Tokens::surface_subtle()` 柔和说明块，展示 `v旧 → v新`、中文更新摘要（`notes`）、包名与体积；SHA-256 默认收进可展开的「校验信息」区域。若存在 `runtimeAbi` 变更，上方显示 `kit::banner(BadgeTone::Warning, ...)` 提醒重启后需联网同步插件。
     - 下载与校验态：页内直接展示 `kit::progress_bar(percent)` 与真实分阶段文案（下载百分比/速率/已下体积 → 校验摘要与签名 → 便携版暂存校验 `12/25`）。
     - 失败态：`kit::banner(BadgeTone::Danger, ...)` 展示明确原因与「重试」「前往网络与代理」恢复入口。
   - **底部开关行**：`kit::card_divider()` + `kit::setting_row` + `kit::switch` 控制「启动时自动检查更新」（在线版默认开，离线版默认关）。
2. **第二张卡「启动与系统」**：用 `kit::setting_row` + `kit::switch` 重写「开机静默启动」；注册受阻时使用 `kit::banner(BadgeTone::Warning, ...)` 说明原因。
3. **第三张卡「离线便携包更新」（次级 / 默认折叠）**：使用 `kit::status_row` + `kit::row_actions`（`⋯` 收纳重新校验/打开目录/清除）；安装版下禁用 ZIP 安装按钮并提示改用在线更新或新版 `Setup.exe`。
4. **精简自定义更新源**：彻底移除自定义清单 URL 输入框、“保存更新源 / 检查已保存的更新源 / 清除更新源”按钮及对应文案。

### 6.3 退出交接时的同源 Win32 原生更新进度窗（`native/src/update_ui.rs`）

- 逻辑尺寸 `420 × 176`（按所在显示器 DPI 换算，居中于原主窗口所在屏），读取当前配置的 `dj_visual::Theme` 语义色（`panel`/`text`/`muted`/`accent`/`border`/`danger`），绘制 `Microsoft YaHei UI`、豆角图标与豆角绿圆角进度条。零 GPUI / HTTP 依赖，无空闲整窗重绘。
- 阶段文案与进度形态：
  - 等待退出：`正在安全关闭旧版本（如有未保存文档请在原窗口确认）…`（跑马灯 + 「取消升级」按钮）；
  - 安装版核验：`正在核验安装包完整性…`（通过后隐藏自身，交给 Inno Setup `/SILENT` 自动进度条；完成后再显示 `升级完成，正在启动新版本…`）；
  - 便携版切换：`正在备份并替换程序文件（12/25）…`（确定性进度条）→ `正在启动新版本…`。
- 原地可恢复状态：
  - 检测到其他 `--profile` 占用目录时切换为温和提示态，提供「重试」与「取消升级」按钮（绝不强杀）；
  - 便携版失败并自动回滚完成后显示“更新失败，已安全还原至旧版本”与原因，提供「重启旧版本」按钮。

### 6.4 主窗口侧栏与应用设置导航树联动提醒

- **主窗口侧栏**（[native/src/rail/draw.rs](../../../native/src/rail/draw.rs)）：`settings` 项在打开时已使用右侧 `accent` 圆点表达 `Status::Open`，为避免视觉冲突：
  - 展开态（`!v.compact`）：在 `Status::Open` 圆点左侧绘制紧凑圆角 `"更新"` 胶囊（`t.selected` 底色、`t.on_selected` 文字、`1px` `t.accent` 描边，确保四套主题对比度均 ≥ 4.5∶1）；
  - 折叠态（`v.compact`）：在应用设置图标右上角 `(u(28) + u(8), cy - u(8))` 绘制带 `1.5px` `base` 描边的 `7px` `t.accent` 实心圆点；
  - 悬停提示追加 ` · 发现主程序新版本`。
- **应用设置导航树**（[plugins/settings/ui/mod.rs](../../../plugins/settings/ui/mod.rs)）：在「系统与数据 → 版本与更新」子项旁绘制同源 `t.accent` 圆点；分组收起时同步浮现在「系统与数据」组头。
- 公共服务 `dj-services.exe` 启动检查完成时通过 `PostMessageW(host_hwnd, WM_APP + 16, available as usize, 0)` 通知宿主，确认已是最新或完成升级后发 `0` 熄灭。

### 6.5 数据与新旧版本兼容

- **`preferences.dat`**：保留旧 `feed`、`auto_feed` 字段的反序列化兼容（`#[serde(default, skip_serializing)]`，读取时忽略旧值，序列化时不再写出）；新增 `auto_host_update: Option<bool>`（`#[serde(default)]`）。避免老用户升级后因 `#[serde(deny_unknown_fields)]` 无法读取配置文件。
- **`.dj2backup` 备份**：`Service::select_backup` 与 `decoded` 继续兼容 2.0.4 导出的备份文件，忽略其中的旧 `feed`，且绝不从备份继承 `auto_host_update = true`。
- **新旧跨版本共存**：
  - 旧宿主不处理 `WM_APP + 16`，自动安全忽略；
  - 便携版使用新版暂存 `dj-core.exe --apply-portable` 可直接平滑升级不支持新参数的旧宿主；
  - 安装版若检测到当前宿主 `host_version` 尚不支持 `--apply-setup`，交接完成后仍提示或由用户确认打开已通过 SHA-256 校验的 `Setup.exe`，不报错卡死。

---

## 7. 发布工具链与验证矩阵

### 7.1 发布工具链（零私钥上云）

1. **`tools/host_release.py`**：
   - 输入：`build.ps1 -Online -Installer` 产出的 4 个文件（Online/Offline × ZIP/Setup）、`--tag`、`--previous`（可选，上个正式版的 `release.json` + `release.sig`）、`--notes`（更新说明文件）、`--generation`（默认取当前 Unix 时间戳，须大于 `previous`）。
   - 校验：核对 4 个文件版本一致且等于 [release-version.txt](../../../release-version.txt)、ZIP 内 `SHA256SUMS.sig` 验签通过、两份 ZIP 的 `runtimeVersion` 和 `runtimeAbi` 一致、版本号高于 `previous`。
   - 输出：在 `host-releases/<tag>/` 写入签名后的 `release.json`、`release.sig`，打印 `Release confirmation`（`release.json` + `release.sig` 原始字节拼接的 SHA-256）。
2. **`tools/confirm_host_release.py` 与 `.github/workflows/host-release.yml`**：
   - 对齐 [plugin-release.yml](../../../.github/workflows/plugin-release.yml) 流程：仅在默认分支手动触发，读取草稿 Release 的 4 个产物 + `release.json` + `release.sig`，校验确认摘要、附件集合与 `previous` 递增关系后，再将草稿转正为最新 Release。

### 7.2 验证矩阵

所有自动化验证均使用独立临时配置、`127.0.0.1` 回环模拟源与测试签名密钥，严禁接触真实用户配置或线上仓库。

| 层级 | 命令 / 用例 | 覆盖目标 |
| --- | --- | --- |
| 宿主单元测试 | `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host` | `host_release` 签名、域分离、防重放/篡改、非法文件名拒绝、4 象限运行形态判定、`WM_APP + 16` 消息常量 |
| 服务单元测试 | `cargo test --locked -p dj-plugin-service --no-default-features --features settings` | 302 CDN 白名单、Range 断点续传、短暂重试与错误分类、旧 `preferences.dat` 与 `.dj2backup` 兼容、去除 `feed` 后的回归 |
| 边界与 UI 规范 | `./tests/native-split.ps1`、`python -B tests/ui-contract.py` | Win32 宿主零 HTTP/ZIP/GPUI 依赖边界；语义色、圆点提醒与更新页规范 |
| 便携版集成回归 | [tests/perf/update.py](../../../tests/perf/update.py) | 回环源检查 → 断点续传 → 篡改拒绝 → 原位替换后路径与开机自启保持 → 非受管用户文件保留 → 模拟锁冲突重试 → 模拟替换中途失败自动回滚 → 未保存编辑器拒绝退出时中止 |
| 安装版集成回归 | [tests/installer_isolated.py](../../../tests/installer_isolated.py) | 独立卸载标识下旧安装版拉取签名 `Setup.exe` → 优雅退出 → `/SILENT` 自动进度条原位升级 → 保留目录/快捷方式/卸载登记/非 `default` `--profile` 重启 → 清理旧包与旧运行时 |
| 界面截图检查 | [tests/perf/views15.py](../../../tests/perf/views15.py) | 主窗口侧栏 `"更新"` 胶囊/折叠圆点、应用设置导航树圆点、更新页（常规、窄窗、深浅色、发现新版/下载中/失败态） |
| 安装向导视觉与流程 | [tests/perf/installer_ui.py](../../../tests/perf/installer_ui.py) | `brand.py` 生成的多 DPI BMP 尺寸校验；首次安装三步截图、手动原位升级跳过选目录/任务页、品牌图渲染 |
| 进度窗与交接单测 | `native/src/update_ui.rs`、`native/src/updater.rs` | DPI 缩放布局与主题色派生、受管文件原子切换、非受管文件保留、模拟中断自动回滚、占用探测 |
| 发行脚本校验 | `tools/host_release.py` + `tools/confirm_host_release.py` 离线测试 | 缺失附件拒绝、版本倒退/同序号篡改拒绝、确认摘要不符拒绝 |

### 7.3 实现后需同步更新的文档

- [ARCHITECTURE.md](../../../ARCHITECTURE.md)：追加 **ADR 005** 与主程序在线升级章节，更新进程通信表（`WM_APP + 16`）。
- [CONTRIBUTING.md](../../../CONTRIBUTING.md)：补充 `host_release.py` 发布步骤与更新验证矩阵条目。
- [README.md](../../../README.md)：更新“应用设置 → 版本与更新”与安装版/便携版在线升级说明，移除自定义清单地址描述。
- 对应发布版本的验收报告（记录实测结果与未覆盖的物理环境限制）。
