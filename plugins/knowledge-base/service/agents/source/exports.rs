use super::*;
use std::collections::HashSet;
const ENTRY: u64 = 512 * MIB;
fn conversations(stream: impl Read, consume: &mut impl FnMut(Value) -> Result<()>) -> Result<()> {
    // Bound both the uncompressed stream and each conversation before deserializing.
    let mut buf = BufReader::new(stream.take(ENTRY + 1));
    let mut total = 0u64;
    let mut state = 0;
    let mut array = false;
    let mut quoted = false;
    let mut escaped = false;
    let mut level = 0;
    let mut obj = Vec::new();
    let mut count = 0;
    loop {
        let chunk = buf.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        let len = chunk.len();
        total += len as u64;
        ensure!(total <= ENTRY, OVERSIZE);
        for &c in chunk {
            if level == 0 {
                if c.is_ascii_whitespace() || (state == 0 && matches!(c, 0xef | 0xbb | 0xbf)) {
                    continue;
                }
                match (state, c) {
                    (0, b'[') => {
                        array = true;
                        state = 1;
                        continue;
                    }
                    (1 | 2, b']') if array => {
                        state = 4;
                        continue;
                    }
                    (2, b',') if array => {
                        state = 3;
                        continue;
                    }
                    (0 | 1 | 3, b'{') => {}
                    _ => bail!(INVALID),
                }
            }
            ensure!(obj.len() < 32 * 1024 * 1024, OVERSIZE);
            obj.push(c);
            if quoted {
                if escaped {
                    escaped = false
                } else if c == b'\\' {
                    escaped = true
                } else if c == b'"' {
                    quoted = false
                }
            } else if c == b'"' {
                quoted = true
            } else if matches!(c, b'{' | b'[') {
                level += 1;
                ensure!(level <= 300, INVALID)
            } else if matches!(c, b'}' | b']') {
                level -= 1;
                if level == 0 {
                    count += 1;
                    ensure!(count <= 50_000, OVERSIZE);
                    consume(serde_json::from_slice(&obj)?)?;
                    obj.clear();
                    state = if array { 2 } else { 4 }
                }
            }
        }
        buf.consume(len);
    }
    ensure!(level == 0 && state == 4, INCOMPLETE);
    Ok(())
}
fn read_file(path: &Path, mut consume: impl FnMut(Value) -> Result<()>) -> Result<()> {
    let held = checked(path)?;
    let f = held.last().context(INVALID)?;
    let before = stamp(f)?;
    if extension(path) == "zip" {
        ensure!(f.metadata()?.len() <= 2048 * MIB, OVERSIZE);
        let mut archive = zip::ZipArchive::new(f)?;
        ensure!(archive.len() <= 25_000, OVERSIZE);
        let mut names = HashSet::new();
        let mut total = 0;
        for i in 0..archive.len() {
            let mut member = archive.by_index(i)?;
            if !member.is_file()
                || member.is_symlink()
                || member.enclosed_name().is_none()
                || !conversation_file(basename(member.name()))
            {
                continue;
            }
            ensure!(names.insert(member.name().to_string()), INVALID);
            total += member.size();
            ensure!(
                names.len() <= 100
                    && total <= 1024 * MIB
                    && member.size() <= ENTRY
                    && (member.size() <= MIB
                        || member.size() <= member.compressed_size().saturating_mul(200)),
                OVERSIZE
            );
            conversations(&mut member, &mut consume)?;
        }
        ensure!(!names.is_empty(), INVALID);
    } else {
        ensure!(f.metadata()?.len() <= ENTRY, OVERSIZE);
        conversations(f, &mut consume)?;
    }
    ensure!(stamp(f)? == before, CHANGED);
    Ok(())
}
fn conversation_file(s: &str) -> bool {
    rx!(r"(?i)^conversations([-_.]\d+)?\.json$").is_match(s)
}
pub(super) fn scan_export(root: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    let paths = if checked(root).is_ok() {
        vec![root.to_owned()]
    } else {
        files(root, 2, |s| conversation_file(s) || s.ends_with(".zip"))?
    };
    ensure!(paths.len() <= 500, OVERSIZE);
    let mut result = vec![];
    let mut warnings = vec![];
    let mut problem = false;
    for p in paths {
        let mark = file_mark(&p).context(CHANGED)?;
        let mut local = vec![];
        let read = read_file(&p, |v| {
            let id = get(&v, &["conversation_id", "id"]);
            if !valid_id(id) || !v["mapping"].is_object() || removed(&v) {
                return Ok(());
            }
            let mut row = Source::from_row(Kind::ChatGpt, root, id, &v);
            row.export_hash = digest(&v);
            row.paths.push(p.clone());
            row.signatures.push(mark.clone());
            local.push(row);
            ensure!(local.len() <= 50000, OVERSIZE);
            Ok(())
        });
        if let Err(e) = read {
            problem = true;
            warnings.push(format!("导出文件 {} 读取失败：{e}", basename(&p.to_string_lossy())));
            continue;
        }
        result.extend(local);
    }
    ensure!(!problem || !result.is_empty(), INVALID);
    Ok((result, warnings))
}
pub(super) fn read_export(row: &Source) -> Result<Vec<Event>> {
    let mut events = None;
    read_file(&row.paths[0], |v| {
        if get(&v, &["conversation_id", "id"]) == row.native && digest(&v) == row.export_hash {
            events = Some(chain(&v)?);
        }
        Ok(())
    })?;
    events.context(CHANGED)
}
fn chain(v: &Value) -> Result<Vec<Event>> {
    let map = v["mapping"].as_object().context(INVALID)?;
    let mut current = get(v, &["current_node"]);
    if current.is_empty() {
        let parents: HashSet<_> = map.values().filter_map(|n| n["parent"].as_str()).collect();
        let mut leaves = map
            .keys()
            .filter(|k| !parents.contains(k.as_str()))
            .collect::<Vec<_>>();
        ensure!(!leaves.is_empty(), "会话的当前分支无法确定");
        // Prefer the latest leaf by message create_time/update_time when multiple branches exist.
        leaves.sort_by_key(|k| {
            let m = &map[k.as_str()]["message"];
            let ts = time(m, &["create_time", "update_time"]);
            (ts, k.as_str())
        });
        current = leaves.last().unwrap().as_str();
    }
    let mut seen = HashSet::new();
    let mut chain = vec![];
    while !current.is_empty() {
        ensure!(seen.insert(current), INVALID);
        let n = map.get(current).context(INCOMPLETE)?;
        chain.push(&n["message"]);
        current = get(n, &["parent"]);
    }
    let mut awaiting = false;
    let mut events = vec![];
    for m in chain.into_iter().rev() {
        let role = match get(&m["author"], &["role"]) {
            "user" => "user",
            "assistant" => "assistant",
            _ => continue,
        };
        if [
            "is_visually_hidden_from_conversation",
            "is_user_system_message",
            "is_system_message",
        ]
        .iter()
        .any(|&k| yes(&m["metadata"][k]))
            || !matches!(get(m, &["channel"]), "" | "final")
            || !matches!(get(m, &["recipient"]), "" | "all")
        {
            continue;
        }
        let c = &m["content"];
        if !matches!(get(c, &["content_type"]), "text" | "multimodal_text") {
            continue;
        }
        let text = c["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                p.as_str().or_else(|| {
                    if p["content_type"] == "text" {
                        p["text"].as_str()
                    } else {
                        None
                    }
                })
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            continue;
        }
        if role == "assistant"
            && (m["end_turn"] == false
                || !matches!(get(m, &["status"]), "" | "finished_successfully"))
        {
            awaiting = true;
            continue;
        }
        events.push(Event {
            role,
            text,
            at: time(m, &["create_time"]),
            failed: false,
        });
        awaiting = role == "user";
    }
    if awaiting {
        let had_assistant = events.iter().any(|e| e.role == "assistant");
        if had_assistant {
            while let Some(last) = events.last() {
                if last.role == "assistant" {
                    break;
                }
                events.pop();
            }
        } else {
            bail!(INCOMPLETE);
        }
    }
    Ok(events)
}
