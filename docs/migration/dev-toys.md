# 开发者工具 · DT

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [dev-toys 1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/manifest.json)。不在随包内置清单中。声明的能力包括 `clipboard.history`、`workspace`。

2.0 对应 [dev-toys 2.7.0](../../plugins/dev-toys/app.json)。窗口、安装和升级的验证范围见 [Preview 12 验收记录](../../tests/reports/S12.md)。

1.x 的 8 个工作台与 2.0 的 46 条命令粒度不同。先按用户任务对应，再逐项看自动联动、交互和输出格式。

**共 36 项**　有对应实现 33　部分对应 3　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 共用操作与结构化数据

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DT-001 | 按名称与关键词检索工具 | 有对应实现 | 搜索覆盖工具标题、命令、分组和常用中英文别名 | 输入中文名称、JWT、Cron 及别名 | [旧A·97](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/App.tsx#L97) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-002 | 重开恢复上一次选中的工具 | 有对应实现 | 按配置加密保存工具 ID，再次打开恢复对应工具，不保存上次处理的内容 | 切到末项关闭后再打开 | [旧A·89](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/App.tsx#L89) [旧A·94](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/App.tsx#L94) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-003 | 粘贴、清空、复制结果 | 有对应实现 | 输入区可直接粘贴、清空。复制结果需要授权 | 在禁止剪贴板访问时再试 | [旧J·60](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L60) [旧J·129](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L129) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-004 | JSON 格式化与 2、4 空格或 Tab | 有对应实现 | 命令参数选择缩进 | 检查嵌套数组和 Unicode | [旧J·11](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L11) [新K·15](../../plugins/dev-toys/engine/src/catalog.rs#L15) |
| DT-005 | JSON 解析失败与错误位置 | 有对应实现 | 解析失败时返回行号、列号和错误消息 | 试多行缺引号、漏逗号和尾逗号 | [旧J·11](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L11) [旧J·18](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L18) [旧J·38](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L38) [新DOC·127](../../plugins/dev-toys/engine/src/document.rs#L127) [新DOC·128](../../plugins/dev-toys/engine/src/document.rs#L128) |
| DT-006 | JSON 压缩 | 有对应实现 | 独立压缩命令 | 检查转义和数值 | [旧J·22](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L22) [新K·36](../../plugins/dev-toys/engine/src/catalog.rs#L36) |
| DT-007 | JSON 转 YAML | 有对应实现 | 提供转换命令 | 嵌套数组、布尔、空值 | [旧J·32](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L32) [新K·37](../../plugins/dev-toys/engine/src/catalog.rs#L37) |
| DT-008 | YAML 转 JSON | 部分对应 | 保留严格 JSON 校验。无法表示的 YAML 标签、键和非有限数值明确报错，避免静默改变其类型。 | 比较普通映射和超出范围输入 | [旧J·42](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx#L42) [新K·38](../../plugins/dev-toys/engine/src/catalog.rs#L38) |

## 编解码

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DT-009 | Base64 文本编码和解码 | 有对应实现 | 分为两条命令 | 中文与多字节原文往返 | [旧E·30](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L30) [旧E·41](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L41) [新K·40](../../plugins/dev-toys/engine/src/catalog.rs#L40) |
| DT-010 | 上下互换结果继续处理 | 有对应实现 | 运行后可交换输入和结果，拒绝使用已过期结果 | 连续编码与解码无手工复制 | [旧E·183](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L183) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-011 | URL 参数编码、解码及错误提示 | 有对应实现 | 两条命令 | 检查百分号、空格和非 ASCII | [旧E·52](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L52) [新K·42](../../plugins/dev-toys/engine/src/catalog.rs#L42) |
| DT-012 | HTML 实体转义和还原 | 有对应实现 | 提供双向转换 | 比较引号、尖括号与数字实体 | [旧E·64](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L64) [旧E·73](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L73) [新K·44](../../plugins/dev-toys/engine/src/catalog.rs#L44) |
| DT-013 | JWT 分段解析与过期提示 | 有对应实现 | 解析结构和过期时间，无签名验证 | 检查无过期时间、过期、格式错误 | [旧E·79](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L79) [旧E·107](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L107) [新CC·121](../../plugins/dev-toys/engine/src/codec.rs#L121) |
| DT-014 | 一键粘贴并解析 JWT | 有对应实现 | JWT 工具提供粘贴并解析按钮 | 验证一次操作取得结果 | [旧E·311](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx#L311) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |

## 哈希与时间

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DT-015 | MD5、SHA-1、SHA-256、SHA-512 | 有对应实现 | 可单项或一次计算四种摘要 | 已知短字符串对照 | [旧H·34](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx#L34) [新K·48](../../plugins/dev-toys/engine/src/catalog.rs#L48) |
| DT-016 | 大写及小写摘要 | 有对应实现 | 通过大小写参数控制 | 切换后字节值保持不变 | [旧H·150](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx#L150) [新K·18](../../plugins/dev-toys/engine/src/catalog.rs#L18) |
| DT-017 | HMAC-SHA1、256、512 | 有对应实现 | 按算法和大小写拆分命令 | 含前后空格的测试密钥 | [旧H·82](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx#L82) [新K·53](../../plugins/dev-toys/engine/src/catalog.rs#L53) |
| DT-018 | 校验值比对 | 有对应实现 | 忽略大小写及首尾空白 | 一致和不一致各一次 | [旧H·273](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx#L273) [新K·59](../../plugins/dev-toys/engine/src/catalog.rs#L59) |
| DT-019 | 输入变化自动刷新哈希 | 有对应实现 | 输入变化后防抖重算哈希，修改输入使旧输出失效 | 连续编辑后检查结果是否仍属旧输入 | [旧H·34](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx#L34) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-020 | 秒和毫秒实时时钟、暂停和继续 | 有对应实现 | 实时时钟按周期更新，支持暂停和继续 | 停留十秒，分别暂停、继续并复制 | [旧T·36](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L36) [旧T·239](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L239) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-021 | 时间戳转本地、UTC、相对时间 | 有对应实现 | 支持秒、毫秒及自动判断 | 核对时区与负时间戳 | [旧T·244](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L244) [新TT·105](../../plugins/dev-toys/engine/src/time.rs#L105) |
| DT-022 | 日期转秒和毫秒 | 有对应实现 | 支持本地日期输入 | 核对午夜与跨日 | [旧T·289](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L289) [新K·63](../../plugins/dev-toys/engine/src/catalog.rs#L63) |
| DT-023 | Cron 解析、错误及后五次执行 | 部分对应 | 按实际 Cron 表达式和起点计算后五次执行，六段式含秒。保留真实推算并拒绝非法日期。 | 检查五或六字段、无效日期 | [旧T·109](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L109) [新TT·188](../../plugins/dev-toys/engine/src/time.rs#L188) |
| DT-024 | 每分钟、每小时、午夜、工作日预设 | 有对应实现 | 四条独立预设 | 核对周末边界与下一次执行 | [旧T·341](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx#L341) [新K·65](../../plugins/dev-toys/engine/src/catalog.rs#L65) |

## 正则与生成器

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DT-025 | 自定义表达式、修饰符和匹配结果 | 部分对应 | 保留 g、i、m、s 标志与 100000 次回溯上限。复杂输入可能被拒绝，避免长期占用计算进程。 | Unicode、捕获组、空匹配、复杂表达式 | [旧R·95](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/regex-tools.tsx#L95) [新K·70](../../plugins/dev-toys/engine/src/catalog.rs#L70) [新RR·92](../../plugins/dev-toys/engine/src/regex.rs#L92) |
| DT-026 | 邮箱、手机号、IPv4、网址、中文、日期、身份证模板 | 有对应实现 | 七条预设 | 普通和边界样本逐个验证 | [旧R·126](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/regex-tools.tsx#L126) [新K·71](../../plugins/dev-toys/engine/src/catalog.rs#L71) |
| DT-027 | 实时高亮和错误反馈 | 有对应实现 | 输入变化后实时刷新匹配和错误反馈 | 连续输入表达式和无效修饰符 | [旧R·141](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/regex-tools.tsx#L141) [旧R·162](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/regex-tools.tsx#L162) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-028 | 批量 UUID、大小写和连字符 | 有对应实现 | 数量及格式参数 | 检查格式、数量和重复项 | [旧G·29](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/generator-tools.tsx#L29) [新K·79](../../plugins/dev-toys/engine/src/catalog.rs#L79) |
| DT-029 | 密码长度、字符集、排除易混字符 | 有对应实现 | 可控制大小写、数字、符号及排除项 | 逐个启用字符类别，检查批量个数 | [旧G·46](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/generator-tools.tsx#L46) [新K·80](../../plugins/dev-toys/engine/src/catalog.rs#L80) |
| DT-030 | 拾色器及 HEX、RGB、HSL 实时换算 | 有对应实现 | 提供系统拾色器、颜色预览和 HEX、RGB、HSL 实时转换 | 分别检查黑白与中间色 | [旧G·317](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/generator-tools.tsx#L317) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |

## 文本差异与二维码

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DT-031 | 按行、词、字符比较 | 有对应实现 | 三种差异命令 | 空字符串、中文及换行 | [旧D·52](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/diff-tools.tsx#L52) [新K·83](../../plugins/dev-toys/engine/src/catalog.rs#L83) |
| DT-032 | 增删统计与可视化 | 有对应实现 | 差异结果按增删着色并显示计数 | 对照新增、删除及位置 | [旧D·102](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/diff-tools.tsx#L102) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-033 | 二维码内容、纠错、尺寸与前背景色 | 有对应实现 | 将配置编码为参数 | 生成后核对尺寸和扫码内容 | [旧Q·19](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L19) [旧Q·117](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L117) [新QQ·20](../../plugins/dev-toys/engine/src/qr.rs#L20) |
| DT-034 | 二维码参数联动的图像预览 | 有对应实现 | 修改内容或参数自动更新二维码 | 连续更改文字、颜色和尺寸，核对重新生成前后的图像 | [旧Q·15](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L15) [旧Q·172](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L172) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-035 | 一键复制二维码图片 | 有对应实现 | 授权后可将二维码 PNG 作为图片复制，操作凭据一次有效 | 粘贴到图像接收端应得到图片 | [旧Q·52](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L52) [旧Q·183](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L183) [2.5 实现](../../plugins/dev-toys/ui/surface.rs) |
| DT-036 | 保存二维码 PNG | 有对应实现 | 需文件权限并指定新文件 | 检查扩展名、解码和同名冲突 | [旧Q·71](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx#L71) [新X·375](../../plugins/dev-toys/ui/surface.rs#L375) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/dev-toys/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/App.tsx) |
| 旧D | [plugins/dev-toys/src/tools/diff-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/diff-tools.tsx) |
| 旧E | [plugins/dev-toys/src/tools/encoder-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/encoder-tools.tsx) |
| 旧G | [plugins/dev-toys/src/tools/generator-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/generator-tools.tsx) |
| 旧H | [plugins/dev-toys/src/tools/hash-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/hash-tools.tsx) |
| 旧J | [plugins/dev-toys/src/tools/json-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/json-tools.tsx) |
| 旧Q | [plugins/dev-toys/src/tools/qrcode-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/qrcode-tools.tsx) |
| 旧R | [plugins/dev-toys/src/tools/regex-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/regex-tools.tsx) |
| 旧T | [plugins/dev-toys/src/tools/time-tools.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/dev-toys/src/tools/time-tools.tsx) |
| 新CC | [plugins/dev-toys/engine/src/codec.rs](../../plugins/dev-toys/engine/src/codec.rs) |
| 新DD | [plugins/dev-toys/engine/src/diff.rs](../../plugins/dev-toys/engine/src/diff.rs) |
| 新DOC | [plugins/dev-toys/engine/src/document.rs](../../plugins/dev-toys/engine/src/document.rs) |
| 新GG | [plugins/dev-toys/engine/src/generator.rs](../../plugins/dev-toys/engine/src/generator.rs) |
| 新K | [plugins/dev-toys/engine/src/catalog.rs](../../plugins/dev-toys/engine/src/catalog.rs) |
| 新QQ | [plugins/dev-toys/engine/src/qr.rs](../../plugins/dev-toys/engine/src/qr.rs) |
| 新RR | [plugins/dev-toys/engine/src/regex.rs](../../plugins/dev-toys/engine/src/regex.rs) |
| 新TT | [plugins/dev-toys/engine/src/time.rs](../../plugins/dev-toys/engine/src/time.rs) |
| 新UI | [runtime/ui/src/main.rs](../../runtime/ui/src/main.rs) |
| 新X | [plugins/dev-toys/ui/surface.rs](../../plugins/dev-toys/ui/surface.rs) |
