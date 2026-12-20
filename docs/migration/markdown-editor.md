# Markdown 编辑器 · MD

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [markdown-editor 1.5.4](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/manifest.json)。随宿主内置 1.5.4。声明的能力包括 `workspace`、`knowledge.base.ingest`。

2.0 对应 [markdown-editor 2.7.0](../../plugins/markdown-editor/app.json)。窗口、安装和升级的验证范围见 [Preview 12 验收记录](../../tests/reports/S12.md)。

对照 1.x 编辑器 1.5.4。编辑模式、文件保存、Git 与知识库联动分别判断。文件目录操作另见[文件工作区](file-workspace.md)。

## Preview 10 实现增量

下方按 1.x 操作列出本轮核查结果。以下是 2.5.0 的源码变更与复验方法，实窗体验仍需验收。

| 编号 | 入口及检查方法 |
| --- | --- |
| MD-002 至 010 | [文档面板](../../plugins/markdown-editor/ui/documents.rs)可切换目录、打开外部文本、导入副本、创建子目录并进入或返回、改名、移入工作区回收站。点击标题进入相对路径编辑，确认改名。另存为创建新文件并切换目录。单独导出 Markdown 保留原文档。临时目录授权关闭后失效，永久默认目录仍由应用设置管理。 |
| MD-011、013、015、021 | [写作工具栏](../../plugins/markdown-editor/ui/mod.rs)复制完整源码。文档面板可为当前文档开启停输 700 毫秒后保存，默认保留恢复草稿。切回窗口检查外部修改，选择重载或忽略。忽略后仍检查保存冲突。重新激活时刷新主题。 |
| MD-016、019、020 | [即时模式](../../plugins/markdown-editor/ui/interaction.rs)仅展开选中行，其他行显示原生预览。长文按选中行前后约 100 行分页。跨行表格、围栏代码、公式和 Mermaid 请用双栏或预览检查。公式使用 Unicode，图表使用文字布局，不支持的内容保留源码。未指定语言的代码也会进行基础高亮，限制前 128 KiB、8192 个匹配。 |
| MD-022、024、026、027、029、030 | 写作栏含 H1 至 H6、缩进与反缩进、行前后插入、全屏切换、撤销与重做。右键显示表格操作栏。核对 Ctrl+Z、Ctrl+Y 和中文输入法，尤其是保存后撤销、跨文件隔离和多行粘贴。即时输入框的本地撤销范围为当前行，切回源码可查看全文编辑历史。 |
| MD-031 至 036 | [版本历史](../../plugins/markdown-editor/ui/versions.rs)手动命名里程碑可包含当前未保存正文。保存时另保留磁盘旧版。复制、删除、比较和恢复分别测试，比较基于已保存正文。 |
| MD-037 至 040 | [Git 操作](../../crates/workspace/src/repository.rs)可初始化、查看状态、填写说明并提交当前文件，读取最近 100 条当前文件提交并比较、复制、恢复，支持打包对象。恢复通过工作区写入并保留快照。离线 HEAD 快捷对照仍只读松散对象。Git 配置与限制见[工作区](file-workspace.md)。 |
| MD-042 | 选中文字后右键显示“收录选区”，确认后只将所选文本发往知识库待审。“收录”仍发送整篇。 |

## Preview 10 操作明细

**共 42 项**　有对应实现 38　部分对应 4　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 文件、切换与保存

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| MD-001 | 新建 Markdown 笔记 | 有对应实现 | 可在本机创建空文档 | 连续新建两篇，检查名称与路径 | [旧A·1136](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1136) [新X·208](../../plugins/markdown-editor/ui/mod.rs#L208) |
| MD-002 | 多工作区切换 | 有对应实现 | 切换本地或外部目录，切换前处理未保存内容。外部授权绑定当前窗口 | 切换后核对文档、工作区和已修改内容 | [旧A·347](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L347) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-003 | 子目录创建、进入、返回和删除 | 有对应实现 | 从文档面板新建子目录，进入、返回或移动到回收站 | 多层目录下新建并恢复 | [旧A·375](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L375) [旧A·395](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L395) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-004 | 编辑标题即联动磁盘改名 | 有对应实现 | 点文档标题可编辑相对路径，确认后执行磁盘改名 | 重命名后检查历史、草稿和打开路径 | [旧A·1096](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1096) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-005 | 在文档列表删除 | 有对应实现 | 文档列表可移入回收站并在工作区恢复 | 确认与取消各一次，已编辑状态不得丢失 | [旧A·1172](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1172) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-006 | 外部打开与导入本地文件 | 有对应实现 | 可直接打开外部文本或将副本导入工作区 | 同名文件不覆盖，核对是否关联外部原件 | [旧A·684](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L684) [旧A·1219](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1219) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-007 | 选择默认保存目录与恢复默认 | 部分对应 | 默认目录在应用设置中与文件工作区共用，重开生效。外部目录授权仍只对当前窗口有效。 | 重开后检查实际新文件位置 | [旧A·602](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L602) [旧A·638](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L638) [新Y·342](../../plugins/file-workspace/ui/surface.rs#L342) |
| MD-008 | 从编辑器调出系统资源管理器打开当前目录 | 有对应实现 | 文档面板可在资源管理器中打开当前目录 | 定位当前子目录，不弹选择器 | [旧A·626](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L626) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-009 | 另存为 | 有对应实现 | 另存到新文件后切换至其目录，拒绝覆盖 | 另存后继续保存，核对两个文件 | [旧A·659](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L659) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-010 | 导出当前 Markdown | 有对应实现 | 独立导出 Markdown 副本，继续编辑当前文档 | 比对中文、换行和扩展名 | [旧A·1201](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1201) [2.5 实现](../../plugins/markdown-editor/ui/documents.rs) |
| MD-011 | 一键复制完整 Markdown | 有对应实现 | 写作栏可完整复制文档源码，不受选区影响 | 有选区时仍能一键复制全文 | [旧A·1243](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1243) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-012 | 本机草稿与重启恢复 | 有对应实现 | 保存恢复草稿，重开提示选择 | 强制离开后恢复，未确认前原文不变 | [旧A·517](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L517) [新X·51](../../plugins/markdown-editor/ui/mod.rs#L51) |
| MD-013 | 停输后自动写回原文件 | 有对应实现 | 可为当前文档开启停输后自动保存，默认仅创建恢复草稿 | 停输后从外部读文件，再执行保存 | [旧A·528](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L528) [旧A·548](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L548) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-014 | 快捷键保存及已保存状态 | 有对应实现 | 可保存并区分只读、已修改与已保存 | 保存一次只写一次新增文本 | [旧A·567](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L567) [新X·80](../../plugins/markdown-editor/ui/mod.rs#L80) [新Q·44](../../tests/reports/S10.md#L44) |
| MD-015 | 检测外部修改、重载或忽略 | 有对应实现 | 激活窗口检测外部改动，可重载或忽略，实际保存时再次核对 | 外部改写后返回，确认不会静默覆盖 | [旧A·411](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L411) [旧A·434](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L434) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |

## 编辑和预览

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| MD-016 | Typora 风格光标所在行即时渲染 | 有对应实现 | 即时模式只编辑当前行，其余行预览。长文分页，跨行结构使用分栏检查 | 移开光标后检查当前行富文本和选区 | [旧A·1738](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1738) [2.5 实现](../../plugins/markdown-editor/ui/interaction.rs) |
| MD-017 | 双栏源码和实时预览 | 有对应实现 | 原生分栏显示 | 编辑后核对两栏内容 | [旧A·1747](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1747) [新X·243](../../plugins/markdown-editor/ui/mod.rs#L243) |
| MD-018 | 隐藏编辑区的独立阅读预览 | 有对应实现 | 可切换预览 | 切回后光标与滚动位置仍需体验 | [旧A·1756](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1756) [新X·244](../../plugins/markdown-editor/ui/mod.rs#L244) |
| MD-019 | 复杂数学公式、Mermaid 与表内 HTML | 部分对应 | 多行推导可逐行转换，新增状态图、时间线等。表内保留嵌套样式、上下标和图片替代文字。仅离线文本排版，复杂内容可回退为源码 | 逐类对照块、行内公式和图表 | [旧A·142](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L142) [旧A·761](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L761) [新R·45](../../README.md#L45) |
| MD-020 | 代码语法着色、脚注和富文本细节 | 部分对应 | 重复脚注使用统一序号，导出可跳到定义。Python、SQL 和常用语言分别着色，每个代码块仍限制前 128 KiB 和 8192 个匹配 | 带语言和无语言的代码、长代码及多次引用同一脚注 | [旧A·158](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L158) [旧A·162](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L162) [旧A·757](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L757) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-021 | 编辑和预览随宿主主题切换 | 有对应实现 | 公共配置中的主题变更同步至编辑和预览 | 切换主题后比较正在打开与重开页面 | [旧A·855](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L855) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-022 | 各级标题、加粗、斜体和删除线 | 有对应实现 | 写作栏提供一至六级标题和行内格式命令 | 分别检查 H1 至 H6 与跨行选区 | [旧A·778](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L778) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-023 | 列表、有序、待办、引用与分隔线 | 有对应实现 | 写作工具栏提供主要标记 | 混合中英文列表对照生成源码 | [旧A·784](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L784) [新X·176](../../plugins/markdown-editor/ui/mod.rs#L176) |
| MD-024 | 列表缩进与反缩进按钮 | 有对应实现 | 列表可对选中行执行缩进、反缩进 | 检查多行嵌套与撤销 | [旧A·788](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L788) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-025 | 链接、行内代码和代码块 | 有对应实现 | 原生插入 Markdown 标记 | 跨行代码和已有链接分别处理 | [旧A·793](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L793) [新X·179](../../plugins/markdown-editor/ui/mod.rs#L179) |
| MD-026 | 当前块前后插入、全屏编辑 | 有对应实现 | 可在当前块前后插入并切换全屏 | 切换全屏后保持原选区 | [旧A·795](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L795) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-027 | 撤销与重做 | 有对应实现 | 提供撤销和重做按钮及键盘操作。即时输入框只维护当前行的本地操作历史 | 打字、格式化及替换后逐次回退 | [旧A·799](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L799) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-028 | 插入表格模板 | 有对应实现 | 表格工具栏提供插入 | 核对光标位置和表头行 | [旧A·1012](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1012) [新X·159](../../plugins/markdown-editor/ui/mod.rs#L159) |
| MD-029 | 表格右键增删行列 | 有对应实现 | 右键打开表格操作栏，提供行列增删操作 | 两张表中只修改选定的一张 | [旧A·918](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L918) [旧A·1018](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1018) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |
| MD-030 | 字数等编辑状态提示 | 部分对应 | 按 Unicode 标量显示字符数，😀 计 1，组合字符可能计多次。汉字逐字、其余字母数字连续计词，避免将代理对拆成两字。每分钟 300 字词 | 中文、空行和 emoji 核对 | [旧A·1867](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1867) [新X·318](../../plugins/markdown-editor/ui/mod.rs#L318) |

## 历史版本与收录

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| MD-031 | 版本快照时间线 | 有对应实现 | 保存时保留旧版，支持添加、查看、比较和恢复快照 | 两次保存后检查可用版本 | [旧V·74](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L74) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-032 | 手动创建并命名里程碑 | 有对应实现 | 可用当前正文创建带名称的里程碑 | 创建后重开仍可定位 | [旧V·174](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L174) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-033 | 删除指定快照 | 有对应实现 | 从版本列表删除指定快照，保留其他版本和当前文件 | 只删除所选版本 | [旧V·233](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L233) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-034 | 历史版本差异比较 | 有对应实现 | 可选择本地快照比较 | 检查中文、换行和空文件 | [旧V·515](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L515) [新X·432](../../plugins/markdown-editor/ui/mod.rs#L432) |
| MD-035 | 一键复制历史版本正文 | 有对应实现 | 可从历史记录复制所选版本的全文 | 复制不替换当前内容 | [旧V·536](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L536) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-036 | 确认后恢复历史版本 | 有对应实现 | 恢复前要求先处理未保存修改 | 取消不改内容，恢复后核对磁盘 | [旧V·544](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L544) [新X·448](../../plugins/markdown-editor/ui/mod.rs#L448) |
| MD-037 | Git 状态及本地 HEAD 对照 | 有对应实现 | Git for Windows 可读取仓库状态、提交和版本内容。旧的 HEAD 快捷对照仅支持松散对象 | 普通和打包对象仓库分开检查 | [旧V·91](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L91) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-038 | 初始化本地 Git 仓库 | 有对应实现 | 在可写的本地目录初始化 Git 仓库 | 仅用临时仓库复验 | [旧V·191](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L191) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-039 | 填写说明并提交当前文件 | 有对应实现 | 输入提交说明，仅提交当前文件，不提交其他已暂存的文件 | 其他文件变更不进入本次提交 | [旧V·207](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L207) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-040 | 按文件查看提交列表、取任意版本比较和恢复 | 有对应实现 | 可在当前文件最近 100 条提交中查看、比较、复制和恢复，恢复前保留快照 | 至少三次提交间选择及还原 | [旧V·98](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L98) [旧V·147](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx#L147) [2.5 实现](../../plugins/markdown-editor/ui/versions.rs) |
| MD-041 | 整篇文档收录到知识库 | 有对应实现 | 确认后传递编辑区当前正文进入待审 | 未保存文本进入预览，原文件不变 | [旧A·1304](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1304) [新X·267](../../plugins/markdown-editor/ui/mod.rs#L267) |
| MD-042 | 右键仅收录选中文字 | 有对应实现 | 右键选取“收录选区”，仅将选中文字送入知识库待审 | 选中一句并核对未包含其他内容 | [旧A·1024](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1024) [旧A·1294](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx#L1294) [2.5 实现](../../plugins/markdown-editor/ui/mod.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/markdown-editor/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/App.tsx) |
| 旧V | [plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/markdown-editor/src/components/VersionHistoryDrawer.tsx) |
| 新B | [plugins/markdown-editor/service/ops.rs](../../plugins/markdown-editor/service/ops.rs) |
| 新C | [crates/workspace/src/git.rs](../../crates/workspace/src/git.rs) |
| 新MODEL | [crates/markdown/src/model.rs](../../crates/markdown/src/model.rs) |
| 新Q | [tests/reports/S10.md](../../tests/reports/S10.md) |
| 新R | [README.md](../../README.md) |
| 新REND | [crates/markdown/src/native.rs](../../crates/markdown/src/native.rs) |
| 新ST | [plugins/settings/ui/prefs.rs](../../plugins/settings/ui/prefs.rs) |
| 新X | [plugins/markdown-editor/ui/mod.rs](../../plugins/markdown-editor/ui/mod.rs) |
| 新Y | [plugins/file-workspace/ui/surface.rs](../../plugins/file-workspace/ui/surface.rs) |
