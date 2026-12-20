/// Group, stable id, display name, input hint and optional second-field hint.
pub type Action = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

type Example = (&'static str, &'static str);

const JSON: &str =
    r#"{"name":"豆角工具箱","version":"2.0.0","features":["开发工具","二维码"],"offline":true}"#;
const YAML: &str = "name: 豆角工具箱\nfeatures:\n  - 开发工具\n  - 二维码\noffline: true";
const INDENT: &str = "缩进可选 2、4 或 tab，默认 2 个空格";
const JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkRvdWppYW8gRGV2ZWxvcGVyIiwiYWRtaW4iOnRydWUsImlhdCI6MTUxNjIzOTAyMiwiZXhwIjoyNTI0NjA4MDAwfQ.POsm7qWkPq6s55V_V-wQ_Q9_hT3iK5R0FwM3j6n-P5M";
const HASH_INPUT: &str = "输入文本或选择文件";
const CASE: &str = "可选 upper 大写或 lower 小写，默认小写";
const HASH: Example = ("Hello 豆角工具箱", "");
const HMAC: Example = ("Hello HMAC", "demo-key");
const CRON: &str = "Cron 表达式，按 [秒] 分 时 日 月 周 排列";
const START: &str = "可选起算时间，留空从本地当前时间推算";
const TEXT: &str = "输入待匹配的文本";
const PATTERN: &str = "输入正则或 /正则/gims，直接输入默认 gi";
const EMAIL: &str = r"/[a-zA-Z0-9_.+-]+@[a-zA-Z0-9-]+\.[a-zA-Z0-9-.]+/gi";
const EMAIL_EXAMPLE: Example = ("欢迎联系 support@doujiao.app 或 admin@example.com。", EMAIL);
const DIFF: Example = (
    "const name = '豆角';\nreturn name;",
    "const name = '豆角工具箱';\nreturn name;",
);

// Keep the examples alongside their actions. Presets populate editable fields.
#[rustfmt::skip]
const CATALOG: &[(Action, Example)] = &[
    (("JSON / YAML", "format-json", "JSON 格式化", "输入 JSON", INDENT), (JSON, "2")),
    (("JSON / YAML", "minify-json", "JSON 压缩", "输入 JSON", ""), ("{\n  \"name\": \"豆角\",\n  \"offline\": true\n}", "")),
    (("JSON / YAML", "json-to-yaml", "JSON 转 YAML", "输入 JSON", ""), (JSON, "")),
    (("JSON / YAML", "yaml-to-json", "YAML 转 JSON", "输入 YAML", INDENT), (YAML, "2")),

    (("编解码", "base64-encode", "Base64 编码", HASH_INPUT, ""), ("Hello 豆角工具箱！", "")),
    (("编解码", "base64-decode", "Base64 解码", "输入 UTF-8 文本的 Base64 编码", ""), ("SGVsbG8g6LGG6KeS5bel5YW3566x77yB", "")),
    (("编解码", "url-encode", "URL 参数编码", "输入要编码的文本或 URL", ""), ("https://doujiao.app/search?q=工具箱&theme=dark", "")),
    (("编解码", "url-decode", "URL 参数解码", "输入百分号编码文本", ""), ("%E8%B1%86%E8%A7%92%20App", "")),
    (("编解码", "html-encode", "HTML 实体转义", "输入包含特殊字符的文本", ""), (r#"<div class="box">Hello & "World"</div>"#, "")),
    (("编解码", "html-decode", "HTML 实体还原", "输入包含 HTML 实体的文本", ""), ("&lt;p&gt;豆角 &amp; 工具箱&lt;/p&gt;", "")),
    (("编解码", "jwt-decode", "JWT 解析", "输入 JWT，仅解析结构和过期时间，不验证签名", ""), (JWT, "")),

    (("哈希", "hash-all", "全部哈希", HASH_INPUT, CASE), HASH),
    (("哈希", "md5", "MD5", HASH_INPUT, CASE), HASH),
    (("哈希", "sha1", "SHA-1", HASH_INPUT, CASE), HASH),
    (("哈希", "sha256", "SHA-256", HASH_INPUT, CASE), HASH),
    (("哈希", "sha512", "SHA-512", HASH_INPUT, CASE), HASH),
    (("哈希", "hmac-sha256", "HMAC-SHA256", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "hmac-sha512", "HMAC-SHA512", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "hmac-sha1", "HMAC-SHA1", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "hmac-sha256-upper", "HMAC-SHA256 大写", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "hmac-sha512-upper", "HMAC-SHA512 大写", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "hmac-sha1-upper", "HMAC-SHA1 大写", "输入消息内容", "输入密钥，保留首尾空白"), HMAC),
    (("哈希", "checksum", "哈希比对", "输入原始哈希或字符串", "输入待比对值，忽略大小写和首尾空白"), ("900150983cd24fb0d6963f7d28e17f72", "900150983CD24FB0D6963F7D28E17F72")),

    (("时间", "time-now", "当前时间", "直接运行获取当前时间和时间戳", ""), ("", "")),
    (("时间", "timestamp-to-date", "时间戳转日期", "输入 Unix 时间戳，留空使用当前时间", "单位可选 s 秒、ms 毫秒或 auto 自动识别"), ("1718000000123", "auto")),
    (("时间", "date-to-timestamp", "日期转时间戳", "输入本地日期时间或 ISO 8601，留空使用当前时间", ""), ("2026-01-01 09:00:00", "")),
    (("时间", "cron", "Cron 解析", CRON, START), ("0 9 * * 1-5", "")),
    (("时间", "cron-minute", "Cron 每分钟", CRON, START), ("* * * * *", "")),
    (("时间", "cron-hour", "Cron 每小时", CRON, START), ("0 * * * *", "")),
    (("时间", "cron-midnight", "Cron 每天午夜", CRON, START), ("0 0 * * *", "")),
    (("时间", "cron-weekdays", "Cron 工作日 9 点", CRON, START), ("0 9 * * 1-5", "")),

    (("正则", "regex", "正则测试", TEXT, PATTERN), EMAIL_EXAMPLE),
    (("正则", "regex-email", "电子邮箱", TEXT, PATTERN), EMAIL_EXAMPLE),
    (("正则", "regex-phone", "中国手机号", TEXT, PATTERN), ("联系电话 13800138000", r"/1[3-9][0-9]{9}/gi")),
    (("正则", "regex-ipv4", "IPv4 地址", TEXT, PATTERN), ("网关 192.168.1.1，回环 127.0.0.1", r"/(?<![0-9])(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)(?:\.(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)){3}(?![0-9])/gi")),
    (("正则", "regex-url", "URL 网址", TEXT, PATTERN), ("访问 https://doujiao.app/search?q=rust 获取更多信息", r#"/https?:\/\/[\w.-]+(?::[0-9]+)?(?:\/[^\s<>"，。]*)?/gi"#)),
    (("正则", "regex-chinese", "中文字符", TEXT, PATTERN), ("Hello 豆角工具箱！", r"/[\u4e00-\u9fa5]+/gi")),
    (("正则", "regex-date", "日期", TEXT, PATTERN), ("日期 2026-01-01", r"/[0-9]{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12][0-9]|3[01])/gi")),
    (("正则", "regex-id", "18 位身份证号", TEXT, PATTERN), ("格式示例 99000020000101000X", r"/[1-9][0-9]{5}(?:18|19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9Xx]/gi")),

    (("生成器", "uuid", "UUID / GUID", "输入数量 1–50，默认 5", "可选 upper 大写、compact 去连字符，用空格组合"), ("5", "")),
    (("生成器", "password", "随机密码", "输入每组长度 6–48，默认 16，共生成 5 组", "选用 A 大写、a 小写、1 数字、! 符号，附加 - 排除 1lI0O"), ("16", "Aa1!-")),
    (("生成器", "color", "颜色换算", "输入六位 HEX 颜色，如 #6366f1", ""), ("#6366f1", "")),

    (("文本差异", "diff-lines", "按行比对", "输入原始文本", "输入修改后的文本"), DIFF),
    (("文本差异", "diff-words", "按词比对", "输入原始文本", "输入修改后的文本"), ("Hello, old world!", "Hello, new world!")),
    (("文本差异", "diff-chars", "按字符比对", "输入原始文本", "输入修改后的文本"), ("豆角 1.0", "豆角 2.0")),

    (("二维码", "qr-code", "生成二维码", "输入文字或网址", "依次输入纠错等级 L/M/Q/H、尺寸 160–360、前景色、背景色"), ("https://doujiao.app", "M 240 #000000 #ffffff")),
];

pub fn actions() -> Vec<Action> {
    CATALOG.iter().map(|(meta, _)| *meta).collect()
}

pub fn example(action: &str) -> Example {
    CATALOG
        .iter()
        .find(|(meta, _)| meta.1 == action)
        .map(|(_, sample)| *sample)
        .unwrap_or_default()
}

pub(crate) fn contains(action: &str) -> bool {
    CATALOG.iter().any(|(meta, _)| meta.1 == action)
}
