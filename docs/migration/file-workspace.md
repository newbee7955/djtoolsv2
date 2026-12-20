# 文件工作区 · FW

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

2.0 对应 [file-workspace 2.7.0](../../plugins/file-workspace/app.json)。窗口、安装和升级的验证范围见 [Preview 12 验收记录](../../tests/reports/S12.md)。

1.x 没有同名独立插件。基准取宿主 WorkspaceService、SDK 桥和 Markdown 的文件入口。这里只核对公共文件能力，编辑细节见 [Markdown](markdown-editor.md)。

## Preview 10 实现增量

下方按 1.x 操作列出本轮核查结果。以下是 2.5.0 的源码变更与复验方法，实窗体验仍需验收。

| 编号 | 入口及检查方法 |
| --- | --- |
| FW-001、003、005 | [文件工作区](../../plugins/file-workspace/ui/surface.rs)按目录身份隔离索引，支持“递归列出此目录”，按 200 项分批显示，扫描上限 10000 项。超过 512 KiB 的 UTF-8 文本可只读预览至 2 MiB。 |
| FW-009 至 012 | 打开当前目录或通过文件操作定位文件。外部文件可从编辑器直接打开、另存后继续编辑，或仅导入副本。删除使用工作区回收站，恢复时拒绝重名。 |
| FW-013、014 | 点击 JPEG、PNG、WebP、BMP、GIF 或 TIFF 读取尺寸、EXIF 头长度与可识别的时间。解码限制 3200 万像素、128 MiB，动图使用首帧。原分辨率 PNG 超过 6 MiB 时发送缩略图，复制原图则由控制器重新读取原文件并写入系统剪贴板。 |
| FW-015 至 017、023 | [版本历史](../../plugins/markdown-editor/ui/versions.rs)支持命名、复制与删除快照。新增名称字段默认为空，已有索引保持可读。文件工作区收录已保存内容，编辑器可收录未保存全文或选区。 |
| FW-018 至 021 | [Git 服务](../../crates/workspace/src/repository.rs)使用标准安装目录中的 Git for Windows。编辑器“版本历史”可初始化、按文件查看提交、比较和恢复。提交者默认为 Doujiao <doujiao@localhost>。禁用全局配置、钩子和网络协议。含自定义配置、外部元数据路径、链接、进行中的合并或超过 20000 项元数据的仓库需使用外部工具。仅读取最近 100 条当前文件提交，恢复仅替换所选文本并保留原文快照，分支和其他文件不变。 |

[合成回归用例](../../crates/workspace/tests/workspace.rs)覆盖只读外部目录、重名保护、版本冲突、递归列表、快照删除与 Git 单文件提交恢复。

## Preview 10 操作明细

**共 23 项**　有对应实现 21　部分对应 2　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 目录和文件

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| FW-001 | 工作目录按作用域解析 | 有对应实现 | 每个目录有独立索引，外部目录需显式授予读写权限 | 切换目录和配置，避免跨库混读 | [旧A·68](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L68) [旧A·76](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L76) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-002 | 选择外部目录及恢复本机目录 | 有对应实现 | 区别只读和明确授权的读写模式 | 关闭窗口后重新检查授权 | [旧A·121](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L121) [旧A·159](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L159) [新X·343](../../plugins/file-workspace/ui/surface.rs#L343) |
| FW-003 | 目录列表、递归扫描和分批返回 | 有对应实现 | 支持递归列出当前目录，每页 200 项，最多 10000 项 | 大目录、不可读子目录、截断提示 | [旧A·227](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L227) [旧A·291](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L291) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-004 | 工作目录边界和敏感路径保护 | 有对应实现 | 原生路径与目录项检查 | 禁用越界路径和目录联接绕行 | [旧A·345](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L345) [旧A·390](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L390) [新D·227](../../crates/workspace/src/disk.rs#L227) |
| FW-005 | 读取文本文件 | 有对应实现 | 小文件可编辑，超过 512 KiB 的 UTF-8 文本可只读预览至 2 MiB | 中文、空文件及超过 512 KiB 样本 | [旧A·435](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L435) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-006 | 写入、创建与替换文档 | 有对应实现 | 有创建、版本检查和受控写入 | 冲突时不覆盖外部改动 | [旧A·471](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L471) [新Y·335](../../crates/workspace/src/lib.rs#L335) [新D·304](../../crates/workspace/src/disk.rs#L304) |
| FW-007 | 新建子目录 | 有对应实现 | 文件夹入口 | 非法名称、重名、深层目录 | [旧A·558](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L558) [新Y·328](../../crates/workspace/src/lib.rs#L328) |
| FW-008 | 改名与移动 | 有对应实现 | 用户操作合并在同一入口 | 同目录改名再跨目录移动 | [旧A·539](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L539) [新X·400](../../plugins/file-workspace/ui/surface.rs#L400) |
| FW-009 | 文件删除和回收 | 部分对应 | 在文件工作区的回收站恢复。副本和恢复位置由工作区校验，保留目录边界，不混入系统回收站。 | 核对恢复位置、同名冲突和系统回收站边界 | [旧A·484](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L484) [旧A·501](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L501) [新C·99](../../crates/workspace/src/changes.rs#L99) |
| FW-010 | 打开系统目录并选中具体文件 | 有对应实现 | 可以打开当前目录或在资源管理器中选中目标文件 | 核对已有目录与文件定位 | [旧A·511](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L511) [旧A·570](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L570) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-011 | 另存内容并选择路径 | 有对应实现 | 另存副本后可切换至新文件，保留原文件 | 指定目标后检查原文件和副本 | [旧A·171](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L171) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-012 | 打开外部文件与拷贝导入 | 有对应实现 | 支持直接打开外部文件与导入副本 | 重名拒绝覆盖，确认实际编辑对象 | [旧A·199](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L199) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-013 | 相册专用图像预览及 EXIF 头读取 | 有对应实现 | JPEG、PNG、WebP、BMP、GIF、TIFF 预览，读取尺寸、EXIF 头和可识别时间 | 非文本图片不应当作普通正文读取 | [旧A·429](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L429) [2.5 实现](../../plugins/file-workspace/ui/surface.rs) |
| FW-014 | 复制原图到系统剪贴板 | 有对应实现 | 复制原分辨率图片。超过 6 MiB 的 PNG 仅在窗口中缩略显示，复制时由控制器重新读取并输出 DIB。限制 3200 万像素、128 MiB 解码数据 | 检查粘贴类型及分辨率 | [旧A·523](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L523) [2.5 实现](../../plugins/runtime-service/src/image_copy.rs) |

## 快照、版本与联动

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| FW-015 | 保存和列出文本快照 | 有对应实现 | 按文件查看自动快照和手动命名的里程碑 | 按文档检查排序及保留策略 | [旧A·599](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L599) [旧A·734](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L734) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| FW-016 | 读取历史与差异 | 有对应实现 | 编辑器可查看历史、比较与恢复 | 同名不同目录之间不串快照 | [旧A·770](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L770) [新Y·374](../../crates/workspace/src/lib.rs#L374) |
| FW-017 | 删除指定历史快照 | 有对应实现 | 删除指定版本，保留其他快照 | 其余版本仍能恢复 | [旧A·783](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L783) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| FW-018 | Git 安装状态、仓库状态 | 有对应实现 | 在版本历史中检查 Git for Windows 和本地仓库状态 | 检验非仓库及不可读仓库 | [旧A·800](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L800) [旧A·844](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L844) [2.5 实现](../../crates/workspace/src/repository.rs) |
| FW-019 | Git 初始化与提交 | 有对应实现 | 可初始化受支持的本地仓库、输入说明并提交当前文件 | 临时副本中核对操作范围 | [旧A·901](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L901) [旧A·942](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L942) [2.5 实现](../../crates/workspace/src/repository.rs) |
| FW-020 | Git 日志和指定提交读取 | 有对应实现 | 可读取最近 100 条当前文件提交，比较和读取所选版本，包含已打包对象 | 普通、打包对象和分支历史分别检查 | [旧A·966](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L966) [旧A·1002](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L1002) [2.5 实现](../../crates/workspace/src/repository.rs) |
| FW-021 | 按版本签出文件 | 有对应实现 | 仅恢复选中文件，保留变更前快照，不切换分支 | 不覆盖其他文件 | [旧A·1013](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts#L1013) [2.5 实现](../../crates/workspace/src/repository.rs) |
| FW-022 | 从列表打开 Markdown 并保存 | 有对应实现 | 独立插件间传递受控文档链接 | 弹出收回后内容仍可保存 | [旧M·684](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L684) [新X·116](../../plugins/file-workspace/ui/surface.rs#L116) [新Q·44](../../tests/reports/S10.md#L44) |
| FW-023 | 从工作区发往知识库 | 部分对应 | 从工作区提交已保存文件或目录。编辑中的内容由编辑器明确提交全文或选区，避免误收未保存草稿。 | 未保存修改应能分清来源 | [旧M·1304](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1304) [新X·471](../../plugins/file-workspace/ui/surface.rs#L471) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [apps/host/src/main/services/workspace-service.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/workspace-service.ts) |
| 旧M | [plugins/markdown-editor/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx) |
| 新B | [crates/workspace/src/browse.rs](../../crates/workspace/src/browse.rs) |
| 新C | [crates/workspace/src/changes.rs](../../crates/workspace/src/changes.rs) |
| 新D | [crates/workspace/src/disk.rs](../../crates/workspace/src/disk.rs) |
| 新G | [crates/workspace/src/git.rs](../../crates/workspace/src/git.rs) |
| 新Q | [tests/reports/S10.md](../../tests/reports/S10.md) |
| 新X | [plugins/file-workspace/ui/surface.rs](../../plugins/file-workspace/ui/surface.rs) |
| 新Y | [crates/workspace/src/lib.rs](../../crates/workspace/src/lib.rs) |
