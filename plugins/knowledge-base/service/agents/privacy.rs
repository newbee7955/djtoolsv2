//! Treat all transcript/model strings as data. The AI boundary accepts only a
//! second, bounded excerpt set. Tool records never enter that set.
use super::*;
use source::{Event, Source};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

#[derive(Default)]
pub(super) struct Material {
    pub evidence: Vec<Evidence>,
    pub fingerprints: Vec<String>,
    pub hash: String,
    pub restricted: bool,
    pub warnings: Vec<String>,
    pub failed: HashSet<String>,
}
fn normalize(text: &str) -> String {
    let mut out=text.nfc().filter(|&c|!matches!(c,'\u{0}'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{7f}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')).collect::<String>();
    for _ in 0..2 {
        if !out.contains('%') {
            break;
        }
        out = rx!(r"(?i)%([0-7][0-9a-f])")
            .replace_all(&out, |m: &regex::Captures| {
                (u8::from_str_radix(&m[1], 16).unwrap_or_default() as char).to_string()
            })
            .into_owned()
    }
    out
}
fn secret(text: &str) -> bool {
    dj_knowledge::sensitive(text)||rx!(r#"(?i)confidential|top secret|private session|do not (share|send|publish|upload)|for internal use only|(privacy|visibility)\s*[:=]\s*private|机密|仅限内部|内部资料|私密会话|禁止外发|不要外发|勿外传|个人隐私|-----BEGIN [A-Z0-9 ]*PRIVATE KEY|(?:sk[-_](?:proj-)?|gh[pousr]_|github_pat_|AKIA|ASIA|AIza|xox[baprs]-)[a-z0-9_-]{12,}|eyJ[\w-]+\.[\w-]+\.[\w-]+|(?:authorization|cookie|password|passwd|passphrase|secret|token|api[-_ ]?key|connection[-_ ]?string|密码|口令|访问令牌|验证码|授权码|密钥)["']?\s*(?:[:=：]|为|是)|(?:Bearer|Basic)\s+\S{12,}|(?:mongodb(?:\+srv)?|postgres(?:ql)?|mysql|redis|amqps?|smb)://|[a-z][a-z0-9+.-]*://[^\s/"'<>]+:[^@/\s"'<>]+@"#).is_match(text)
}
fn mask(text: &str) -> String {
    rx!(r#"(?i)[a-z][a-z0-9+.-]*://[^\s"'<>，。；]+|[\w.+-]+@[\w.-]+\.[a-z]{2,}|(?:[\w-]+\.)+(?:local|internal|corp|lan|intranet)\b|(?:\d{1,3}\.){3}\d{1,3}|(?:[a-f\d]{0,4}:){3,7}[a-f\d]{0,4}|(?:[a-z]:[\\/]|\\\\|/(?:home|Users|private|mnt|var|opt|tmp)/)[^\r\n"'<>，。；,;]+|(?:\+?\d{1,3}[\s-])?(?:1[3-9]\d{9}|\d{3}[- ]\d{3}[- ]\d{4})|\d{17}[\dXx]|(?:\d{4}[\s-]?){3,4}\d{4}|(?:data:[^,\s]+;base64,)?[a-z0-9+/=_-]{48,}"#).replace_all(text,"[已脱敏]").into_owned()
}
fn script(line: &str) -> bool {
    // Require real SQL/code/script structure; never drop prose that merely
    // mentions file extensions (.rs/.go/.py/.ts/.sql) or bare English verbs.
    let structured = rx!(r#"(?ix)(?:\b(?:SELECT\s+.*(?:\s+FROM\b|;)|INSERT\s+INTO\b|DELETE\s+FROM\b|REPLACE\s+INTO\b|UPDATE\s+\S+\s+SET\b|(?:CREATE|ALTER|DROP|TRUNCATE)\s+(?:TEMPORARY\s+)?(?:TABLE|VIEW|INDEX|DATABASE|TRIGGER|FUNCTION|PROCEDURE)\b|WITH\s+\w+\s+AS\s*\(|GRANT\s+.+\s+ON\b))|^\s*(?:FROM\s+[\w.`"\[\]]+|WHERE\s+[\w.`"\[\]]+\s*(?:=|<|>|!=|<>|\bIS\b|\bIN\b|\bLIKE\b)|(?:LEFT|RIGHT|INNER|OUTER|CROSS)\s+JOIN\s+[\w.`"\[\]]+|ORDER\s+BY\s+[\w.`"\[\]]+|GROUP\s+BY\s+[\w.`"\[\]]+|VALUES\s*\(|EXPLAIN\s+(?:ANALYZE\s+)?(?:SELECT|UPDATE|DELETE|INSERT)\b|SHOW\s+TABLES\b)|(?:^|[\s:])(?:const|let|var)\s+\w+\s*[:=]|(?:function|def|class)\s+\w+\s*[\(\{:]|(?:print|console\.\w+|require|exec|eval|fetch|alert)\s*\(|(?:npm|npx|pnpm|yarn|bash|pwsh|powershell|cmd|docker|kubectl|psql|mysql|python3?|node|git)\s+(?:run|status|exec|pull|push|commit|add|clone|build|apply|test|install|checkout|merge|[-./\\])|^\s*(?:\$\s|\x23!|PS\s+[a-z]:|(?:sudo|echo|export|curl|wget|chmod|mkdir|rm|cat|Get-ChildItem|Start-Process|Remove-Item|Write-Host)\s+)|<script\b|(?:\x60{3,}|~{3,})"#).is_match(line);
    structured
        || rx!(r#"^\s*SELECT\s+(?:\*|[\w.`"\[\]]+(?:\s*,\s*[\w.`"\[\]]+)*)\s*;?\s*$"#).is_match(line)
}
fn sql_head(probe: &str) -> bool {
    rx!(r#"^\s*(?:SELECT\b|INSERT\s+INTO\b|UPDATE\s+\S+\s+SET\b|DELETE\s+FROM\b|CREATE\s+(?:TEMPORARY\s+)?(?:TABLE|VIEW|INDEX|DATABASE|TRIGGER|FUNCTION|PROCEDURE)\b|ALTER\s+(?:TABLE|VIEW|INDEX|DATABASE)\b|WITH\s+\w+\s+AS\s*\()"#).is_match(probe)
        || rx!(r#"(?i)^\s*(?:INSERT\s+INTO\b|UPDATE\s+\S+\s+SET\b|DELETE\s+FROM\b|CREATE\s+(?:TEMPORARY\s+)?(?:TABLE|VIEW|INDEX|DATABASE|TRIGGER|FUNCTION|PROCEDURE)\b|ALTER\s+(?:TABLE|VIEW|INDEX|DATABASE)\b|WITH\s+\w+\s+AS\s*\()"#).is_match(probe)
}
fn unsafe_text(text: &str) -> bool {
    rx!(r#"(?im)(?:<|&lt;|\[)\s*/?\s*(?:think(?:ing)?|analysis|reasoning|scratchpad|chain[_-]of[_-]thought|tool|function|invoke|command|stdout|stderr|log|stack|attachment|system|environment_context|(?:skills_)?instructions|permissions|app-context|collaboration|developer)|<\|(?:analysis|thinking|tool|commentary)\|>|["'](?:arguments|reasoning_content|tool[_-]?\w+|function_call|stdout|stderr|attachment\w*|cmd|command)["']\s*:|(?:type|role|channel)["']?\s*:\s*["']?(?:analysis|reasoning|thinking|tool|function|commentary)|(?:思考过程|思维链|内心独白|内部推理|推理过程|助手分析|工具(?:调用|输出|响应|返回|结果)|命令(?:输出|返回)|运行日志|错误堆栈|堆栈跟踪|chain.of.thought|thinking|reasoning|analysis|tool[ _-]?(?:calls?|results?|outputs?)|stdout|stderr|stack trace|logs?|附件)\s*[:：]|Traceback \(most recent call last\)|Exception in thread|Chunk ID|Wall time|Original token count|Process exited with code|Final output|Script running with cell ID|exit code\s*[:：]?\s*-?\d+|^\s*(?:at\s+.+:\d+|File\s+"[^"]+",\s+line|Caused by:|[\w.$]*(?:Exception|Error):|(?:\[[^]]+\]\s*)?(?:TRACE|DEBUG|INFO|WARN|ERROR|FATAL)\b|diff --git|@@ [+-]|!\[|assistant.+to=)|nodeRepl\.|tools\.exec_command|mcp__\w+__|ignore (?:previous|all|prior) instructions|忽略(?:之前|以上|所有|前面).{0,5}指令"#).is_match(&text.replace("\\n","\n"))
}
#[derive(Default)]
struct Redactions {
    pem: usize,
    tag: usize,
    fence: usize,
    sql: usize,
    secret: usize,
    unsafe_line: usize,
    script: usize,
    masked: usize,
}
impl Redactions {
    fn total(&self) -> usize {
        self.pem
            + self.tag
            + self.fence
            + self.sql
            + self.secret
            + self.unsafe_line
            + self.script
            + self.masked
    }
    fn merge(&mut self, other: &Self) {
        self.pem += other.pem;
        self.tag += other.tag;
        self.fence += other.fence;
        self.sql += other.sql;
        self.secret += other.secret;
        self.unsafe_line += other.unsafe_line;
        self.script += other.script;
        self.masked += other.masked;
    }
    fn summary(&self) -> String {
        let mut parts = Vec::new();
        for (label, n) in [
            ("密钥块", self.pem),
            ("标签", self.tag),
            ("代码块", self.fence),
            ("SQL", self.sql),
            ("敏感行", self.secret),
            ("隐藏/日志", self.unsafe_line),
            ("脚本", self.script),
            ("脱敏项", self.masked),
        ] {
            if n > 0 {
                parts.push(format!("{label} {n}"));
            }
        }
        parts.join("、")
    }
}
#[derive(Default)]
struct Guard {
    open: Vec<String>,
    fence: Option<char>,
    sql: bool,
    pem: bool,
    counts: Redactions,
}
impl Guard {
    fn clean(&mut self, raw: &str) -> (String, bool) {
        self.filtered(raw, true)
    }
    // Link resolution needs the literal path. The unmasked version never
    // escapes documents(), and is never used for evidence or a prompt.
    fn filtered(&mut self, raw: &str, redact: bool) -> (String, bool) {
        let input = normalize(raw);
        let restricted = secret(&input.nfkc().collect::<String>()) || self.pem;
        let mut result = vec![];
        for line in input.lines() {
            let trimmed = line.trim();
            let probe = trimmed.nfkc().collect::<String>();
            if self.pem || probe.contains("-----BEGIN") && probe.contains("PRIVATE KEY") {
                self.pem = !probe.contains("-----END");
                self.counts.pem += 1;
                continue;
            }
            let mut blocked = !self.open.is_empty();
            for m in rx!(r"(?i)(?:<|&lt;)\s*(/?)\s*(think(?:ing)?|reasoning(?:[_-]content)?|analysis|scratchpad|chain[_-]of[_-]thought|tool[_-]?(?:calls?|results?|uses?|outputs?)|function[_-]?(?:calls?|results?)|command[_-]?\w+|local-command-\w+|stdout|stderr|logs?|stack[_-]?trace|attachments?|system[_-]reminder|system_prompt|environment_context|(?:skills_)?instructions|permissions instructions|app-context|collaboration_mode|developer_message|script)\b[^<>]*?(/?)\s*(?:>|&gt;)").captures_iter(&probe){
                blocked=true;
                let name=m[2].to_lowercase();
                if &m[1]=="/"{if self.open.last()==Some(&name){self.open.pop();}}
                else if &m[3]!="/"{self.open.push(name)}
            }
            if blocked {
                self.counts.tag += 1;
                continue;
            }
            if let Some(c) = self.fence {
                if probe
                    .trim_start_matches('>')
                    .trim()
                    .starts_with(&c.to_string().repeat(3))
                {
                    self.fence = None
                }
                self.counts.fence += 1;
                continue;
            }
            if let Some(m) = rx!(r"^[\s>]*(?:[-+*]\s+)?(\x60{3,}|~{3,})").captures(&probe) {
                self.fence = m[1].chars().next();
                self.counts.fence += 1;
                continue;
            }
            if self.sql {
                self.sql = !probe.is_empty() && !probe.ends_with(';');
                self.counts.sql += 1;
                continue;
            }
            if secret(&probe) {
                self.counts.secret += 1;
                continue;
            }
            if unsafe_text(&probe) {
                self.counts.unsafe_line += 1;
                continue;
            }
            if script(&probe) {
                if sql_head(&probe) && !probe.ends_with(';') {
                    self.sql = true;
                    self.counts.sql += 1;
                } else {
                    self.counts.script += 1;
                }
                continue;
            }
            let masked = if !redact {
                trimmed.to_string()
            } else if mask(&probe) != probe {
                self.counts.masked += 1;
                mask(&probe)
            } else {
                let m = mask(trimmed);
                if m != trimmed {
                    self.counts.masked += 1;
                }
                m
            };
            if !masked.is_empty() && masked != "[已脱敏]" {
                result.push(masked)
            }
        }
        (result.join("\n"), restricted)
    }
}
pub(super) fn metadata(text: &str) -> (String, bool) {
    let (out, private) = Guard::default().clean(text);
    if private {
        return ("[私密会话]".into(), true);
    }
    (
        out.replace(['\r', '\n', '\t'], " ")
            .chars()
            .take(240)
            .collect(),
        false,
    )
}
pub(super) fn safe_excerpt(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= limit
        && !secret(text)
        && !unsafe_text(text)
        && !script(text)
}
pub(super) fn safe_generated(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= limit
        && !text.contains("[已脱敏]")
        && !secret(text)
        && !unsafe_text(text)
        && !script(text)
        && mask(text) == text
        && Guard::default().clean(text).0 == normalize(text)
}
fn documents(row: &Source, events: &[Event], warnings: &mut Vec<String>) -> Result<Vec<Event>> {
    ensure!(
        row.task.paths.len() == 1 && row.task.kind != Kind::ChatGpt,
        "此会话不支持附加文档"
    );
    let root = Path::new(&row.task.paths[0]);
    ensure!(
        root.is_absolute() && root.file_name().is_some(),
        "项目路径无效"
    );
    let dir = root.join("docs").join("design");
    let mut names = vec![];
    for e in events {
        // Reset Guard per message so an unclosed fence or tag cannot hide later messages.
        let mut state = Guard::default();
        let (visible, sensitive) = state.filtered(&e.text, false);
        if e.role != "assistant" || visible.is_empty() || sensitive {
            continue;
        }
        for m in rx!(r#"(?im)(?:^|[\s(（"'\x60\[])(file:///[^\s"'\x60<>()\[\]]+?\.md|[a-z]:[\\/][^\s"'\x60<>()\[\]]+?\.md|(?:\./)?docs[\\/]design[\\/][^\\/:*?"<>|\x60\[\]\r\n()]{1,160}?\.md)(?:$|[\s\x23)"'\x60\]，。；、）])"#).captures_iter(&visible){
            let path=if m[1].to_ascii_lowercase().starts_with("file:"){
                let Ok(url)=url::Url::parse(&m[1])else{continue};
                if url.host().is_some()||url.query().is_some()||url.fragment().is_some(){continue}
                let Ok(path)=url.to_file_path()else{continue};
                path
            }else{root.join(&m[1])};
            if !path.parent().is_some_and(|p|p.to_string_lossy().replace('\\',"/").eq_ignore_ascii_case(&dir.to_string_lossy().replace('\\',"/"))){continue}
            let Some(name)=path.file_name().and_then(|s|s.to_str())else{continue};
            if name.starts_with(['.',' ']) || script(name) || names.contains(&path){continue}
            names.push(path);
        }
    }
    if names.len() > 3 {
        warnings.push("已跳过前 3 份以外的设计文档".into())
    }
    let mut docs = vec![];
    let mut budget = 210_000;
    for (i, p) in names.into_iter().take(3).enumerate() {
        match source::document(&p) {
            Ok(doc) if doc.text.chars().count() <= budget => {
                budget -= doc.text.chars().count();
                docs.push(doc)
            }
            _ => warnings.push(format!(
                "第 {} 份设计文档无法安全读取或超出长度限制，已跳过",
                i + 1
            )),
        }
    }
    warnings.push(
        if docs.is_empty() {
            "本次未使用设计文档"
        } else {
            "文档时间为文件修改时间，实施状态仍需核实"
        }
        .into(),
    );
    Ok(docs)
}
pub(super) fn prepare(row: &Source, salt: &str, docs: bool) -> Result<Material> {
    let mut events = row.read()?;
    let mut out = Material {
        restricted: row.restricted,
        ..Default::default()
    };
    if docs {
        events.extend(documents(row, &events, &mut out.warnings)?)
    }
    let mut redactions = Redactions::default();
    let mut redacted = false;
    for (i, e) in events.into_iter().enumerate() {
        let fp = digest(&(salt, &row.task.id.key, i, e.role, &e.text, e.at, e.failed));
        out.fingerprints.push(fp.clone());
        // Reset Guard per message so an unclosed fence/tag/SQL block cannot wipe the rest of the session.
        let mut state = Guard::default();
        let (text, restricted) = if e.role == "tool" {
            (e.text.clone(), false)
        } else {
            state.clean(&e.text)
        };
        redactions.merge(&state.counts);
        out.restricted |= restricted;
        redacted |= text != e.text || state.counts.total() > 0;
        let mut chars = text.chars();
        let mut part = 0;
        loop {
            let excerpt = chars
                .by_ref()
                .take(if e.role == "document" { 1500 } else { 1600 })
                .collect::<String>();
            if excerpt.is_empty() {
                break;
            }
            let id = digest(&(&fp, part));
            if e.failed {
                out.failed.insert(id.clone());
            }
            out.evidence.push(Evidence {
                id,
                role: e.role.into(),
                text: excerpt,
                at: e.at,
            });
            part += 1;
        }
    }
    if redacted {
        let detail = redactions.summary();
        out.warnings.push(if detail.is_empty() {
            "已过滤敏感信息、隐藏内容或脚本".into()
        } else {
            format!(
                "已过滤敏感信息、隐藏内容或脚本（共 {} 处：{detail}）",
                redactions.total()
            )
        })
    }
    if out.restricted {
        out.warnings.push("此会话仅允许本地解析、私密收录".into())
    }
    out.hash = digest(&(1, &out.fingerprints, out.restricted, docs));
    Ok(out)
}
