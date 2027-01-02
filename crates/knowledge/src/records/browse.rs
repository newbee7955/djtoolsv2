use super::*;
use std::collections::BTreeSet;

fn source_name(s: &str) -> String {
    for prefix in ["工作区", "Jira", "Confluence", "AI 会话"] {
        if s.starts_with(prefix) {
            return prefix.to_string();
        }
    }
    s.to_string()
}

fn row(db: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let tags: Vec<String> = db.get::<_, String>(5)?.lines().map(String::from).collect();
    let kind = kind(&tags);
    let c = Card {
        id: db.get(0)?,
        version: db.get(1)?,
        published: db.get(2)?,
        title: db.get(3)?,
        category: db.get(4)?,
        tags,
        source: db.get(6)?,
        reference: db.get(7)?,
        review: db.get(8)?,
        private: db.get(9)?,
        favorite: db.get(10)?,
        paused: db.get(11)?,
        archived: db.get(12)?,
        trashed: db.get(13)?,
        updated_at: db.get(14)?,
        summary: db.get(15)?,
        body: String::new(),
    };
    Ok(Row {
        card: c,
        kind,
        captured: db.get(16)?,
        undo: db.get(17)?,
        score: 0,
        replaced: false,
        affected_turns: 0,
    })
}
fn matches(c: &Card, filter: Filter) -> bool {
    match filter {
        Filter::All => true,
        Filter::Published | Filter::Search => {
            c.published == Some(c.version) && !c.paused && !c.private
        }
        Filter::Review => c.review,
        Filter::Favorite => c.favorite,
        Filter::Draft => !c.review && c.published != Some(c.version),
        Filter::Paused => c.paused,
        Filter::Private => c.private,
        Filter::Archived => c.archived,
        Filter::Trash => c.trashed,
    }
}
fn in_range(q: &Query, t: i64) -> bool {
    q.from.is_none_or(|start| t >= start) && q.until.is_none_or(|end| t < end)
}

fn strip_template_headers(body: &str) -> &str {
    let mut rest = body.trim_start();
    if let Some(after_open) = rest.strip_prefix("---\n") {
        if let Some(end) = after_open.find("\n---") {
            let tail = &after_open[end + 4..];
            rest = tail.strip_prefix('\n').unwrap_or(tail).trim_start();
        }
    }
    if let Some((_, raw)) = rest.split_once("\n## 原文\n") {
        return raw.trim();
    }
    if let Some(raw) = rest.strip_prefix("> **摘要**：") {
        if let Some((_, tail)) = raw.split_once("\n\n") {
            return tail.trim();
        }
    }
    rest
}

fn terms_from_text(title: &str, body: &str) -> HashSet<(char, char)> {
    let mut prev = ' ';
    title
        .chars()
        .chain(std::iter::once(' '))
        .chain(strip_template_headers(body).chars().take(4000))
        .filter(|c| c.is_alphanumeric())
        .map(|s| {
            let t = s.to_ascii_lowercase();
            let pair = (prev, t);
            prev = t;
            pair
        })
        .collect()
}

fn terms(c: &Card) -> HashSet<(char, char)> {
    terms_from_text(&c.title, &c.summary)
}
// The first comparable window may start after a generated prefix.
fn vector_start(db: &Connection, id: i64, v: i64) -> Result<Option<usize>> {
    let c = store::eligible_card(db, id, v, true)?;
    Ok(crate::evidence::raw_start(db, &c)?.map(|lo| c.body[..lo].chars().count()))
}

// Compare only locally available normalized vectors from the same model.
// Never use a previous publication to score an unapproved edit.
fn semantic(db: &Connection, anchor: &Card) -> Result<HashMap<i64, u8>> {
    let mut scores: HashMap<i64, u8> = HashMap::new();
    let mut first = db.prepare(
        "SELECT v.model,v.embedding FROM vectors v JOIN eligible e
        ON v.id=e.id AND v.version=e.head AND e.published=e.head
        WHERE e.id=? AND e.head=? AND v.start=?",
    )?;
    let mut others = db.prepare(
        "SELECT v.id,v.embedding,v.version,v.start FROM vectors v JOIN eligible e
        ON v.id=e.id AND v.version=e.head AND e.published=e.head
        WHERE v.model=? AND e.id<>?",
    )?;
    if anchor.private
        || anchor.paused
        || anchor.archived
        || anchor.trashed
        || anchor.published != Some(anchor.version)
    {
        return Ok(scores);
    }
    let Some(start) = vector_start(db, anchor.id, anchor.version)? else {
        return Ok(scores);
    };
    let mut anchors = first.query(params![anchor.id, anchor.version, start])?;
    let mut starts = HashMap::new();
    while let Some(base) = anchors.next()? {
        let query = base.get_ref(1)?.as_blob()?;
        if query.is_empty() || query.len() > 32768 * 4 || !query.len().is_multiple_of(4) {
            continue;
        }
        let mut candidates = others.query(params![base.get_ref(0)?.as_blob()?, anchor.id])?;
        while let Some(candidate) = candidates.next()? {
            let bytes = candidate.get_ref(1)?.as_blob()?;
            if bytes.len() != query.len() {
                continue;
            }
            let cos = query
                .as_chunks::<4>()
                .0
                .iter()
                .zip(bytes.as_chunks::<4>().0)
                .map(|(&a, &b)| f64::from(f32::from_le_bytes(a)) * f64::from(f32::from_le_bytes(b)))
                .sum::<f64>();
            if cos.is_finite() && cos > 0.65 {
                let id = candidate.get(0)?;
                let start: usize = candidate.get(3)?;
                if let std::collections::hash_map::Entry::Vacant(entry) = starts.entry(id) {
                    entry.insert(vector_start(db, id, candidate.get(2)?)?);
                }
                if !starts[&id]
                    .is_some_and(|lo| start >= lo && (start - lo) % crate::vector::STRIDE == 0)
                {
                    continue;
                }
                let value = scores.entry(id).or_default();
                *value = (*value).max((cos.min(1.) * 100.).round() as u8);
            }
        }
    }
    Ok(scores)
}
fn rank(db: &Connection, rows: &mut Vec<Row>, anchor: i64) -> Result<()> {
    let Some(origin) = rows.iter().find(|r| r.card.id == anchor) else {
        rows.clear();
        return Ok(());
    };
    let scores = semantic(db, &origin.card)?;
    let root = space(&origin.card.category).to_string();
    let mut body_stmt = db.prepare(
        "SELECT substr(body,1,4500) FROM revisions WHERE id=?1 AND version=?2",
    )?;
    let load_body = |stmt: &mut rusqlite::Statement<'_>, c: &Card| -> String {
        stmt.query_row(params![c.id, c.version], |r| r.get::<_, String>(0))
            .unwrap_or_else(|_| c.summary.clone())
    };
    let origin_body = load_body(&mut body_stmt, &origin.card);
    let terms_a = if origin_body.is_empty() {
        terms(&origin.card)
    } else {
        terms_from_text(&origin.card.title, &origin_body)
    };
    rows.retain_mut(|r| {
        if r.card.id == anchor || r.card.private || r.replaced {
            return false;
        }
        let body = load_body(&mut body_stmt, &r.card);
        let other = if body.is_empty() {
            terms(&r.card)
        } else {
            terms_from_text(&r.card.title, &body)
        };
        let lexical = (200 * terms_a.intersection(&other).count()
            / (terms_a.len() + other.len()).max(1)) as u8;
        r.score = lexical.max(scores.get(&r.card.id).copied().unwrap_or_default());
        // Slightly prefer same-space candidates on ties without hiding cross-space duplicates.
        if space(&r.card.category) == root && r.score > 0 && r.score < 100 {
            r.score = r.score.saturating_add(1);
        }
        r.score >= 25
    });
    rows.sort_by_key(|r| std::cmp::Reverse((r.score, r.card.updated_at, r.card.id)));
    Ok(())
}
fn duplicates(db: &Connection, rows: &mut Vec<Row>) -> Result<()> {
    let mut keys = HashSet::new();
    let mut matches = HashSet::new();
    for r in rows.iter() {
        let title = r.card.title.trim().to_lowercase();
        if !keys.insert(title.clone()) {
            matches.insert(title);
        }
    }
    let ids:HashSet<i64>=db.prepare("SELECT id FROM (SELECT e.id,count(*) OVER (PARTITION BY r.digest) n FROM entries e JOIN revisions r ON e.id=r.id AND r.version=e.head WHERE NOT(e.trashed OR e.archived OR e.private)) WHERE n>1")?
        .query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
    rows.retain(|r| {
        matches.contains(&r.card.title.trim().to_lowercase()) || ids.contains(&r.card.id)
    });
    rows.sort_by_cached_key(|r| r.card.title.to_lowercase());
    Ok(())
}

fn timeline(db: &Connection, v: &mut View, rows: &[Row]) -> Result<()> {
    let by_id: HashMap<_, _> = rows.iter().map(|r| (r.card.id, r)).collect();
    let mut activity: Vec<(i64, i64, i64, String)> = vec![];
    let mut stmt=db.prepare("SELECT created_at,id,version,label FROM events WHERE (?1 IS NULL OR created_at>=?1) AND (?2 IS NULL OR created_at<?2) ORDER BY rowid DESC")?;
    let events = stmt.query_map(params![v.query.from, v.query.until], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })?;
    for entry in events {
        let e = entry?;
        if by_id.contains_key(&e.1) {
            activity.push(e)
        }
    }
    for r in rows {
        if !r.card.source.starts_with("AI 会话") {
            continue;
        }
        if let Some(t) = r
            .card
            .tags
            .iter()
            .find_map(|s| s.strip_prefix("发生时间:")?.parse::<i64>().ok())
        {
            if in_range(&v.query, t) {
                activity.push((t, r.card.id, r.card.version, "会话证据".into()));
            }
        }
    }
    activity.sort_by_key(|e| std::cmp::Reverse(e.0));
    v.total = activity.len();
    v.query.offset = valid_offset(v.query.offset, v.total);
    v.events = activity
        .into_iter()
        .skip(v.query.offset)
        .take(PAGE_SIZE)
        .map(|(time, id, version, label)| {
            let r = by_id[&id];
            let c = &r.card;
            Activity {
                id,
                time,
                version,
                label,
                title: c.title.clone(),
                source: source_name(&c.source),
                category: path(&c.category).into(),
                private: c.private,
                kind: r.kind.clone(),
                replacement: if r.replaced {
                    v.edges
                        .iter()
                        .find(|e| e.relation == Relation::Replaces && e.target.0 == id)
                        .map(|e| (e.source.0, e.first.clone()))
                } else {
                    None
                },
            }
        })
        .collect();
    v.edges.clear();
    Ok(())
}
fn valid_offset(offset: usize, total: usize) -> usize {
    offset.min(total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE)
}

// Source tracking is optional. Never infer remote deletion from a missing
// title, a paused revision, an inaccessible file or a network error.
fn missing(db: &Connection) -> Result<HashSet<i64>> {
    if !db
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='connector_items'")?
        .exists([])?
    {
        return Ok(HashSet::new());
    }
    Ok(db
        .prepare("SELECT entry FROM connector_items WHERE missing=1 AND entry IS NOT NULL")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn invalid(item: &Row) -> bool {
    let c = &item.card;
    let malformed_type = !(2..=32).contains(&item.kind.len())
        || !item.kind.starts_with(|c: char| c.is_ascii_lowercase())
        || !item
            .kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
    if malformed_type || c.tags.iter().filter(|s| s.starts_with("类型:")).count() > 1 {
        return true;
    }
    if c.source == "AI 会话" {
        return !matches!(
            c.reference.split('/').next(),
            Some("Codex" | "ChatGPT" | "ZCode" | "Antigravity" | "Claude Code")
        ) || c.reference.split('/').count() != 3
            || c.tags
                .iter()
                .filter_map(|s| s.strip_prefix("发生时间:"))
                .any(|t| t.parse::<i64>().is_err());
    }
    !organize::safe_path(&c.category)
}

fn count_path(counts: &mut BTreeMap<String, usize>, cat: &str) {
    for end in cat
        .match_indices('/')
        .map(|(i, _)| i)
        .chain(std::iter::once(cat.len()))
    {
        if end > 0 {
            *counts.entry(cat[..end].into()).or_default() += 1;
        }
    }
}
fn directory(db: &Connection, query: Query) -> Result<View> {
    let mut v = View {
        query,
        ..Default::default()
    };
    let mut categories = BTreeMap::new();
    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut stmt=db.prepare("SELECT r.category,r.tags FROM eligible e JOIN revisions r ON r.id=e.id AND r.version=e.published")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        count_path(&mut categories, path(row.get_ref(0)?.as_str()?));
        let labels: Vec<_> = row
            .get_ref(1)?
            .as_str()?
            .lines()
            .map(String::from)
            .collect();
        *types.entry(kind(&labels)).or_default() += 1;
        for tag in labels {
            if !tag.starts_with("类型:") && !tag.starts_with("发生时间:") {
                *tags.entry(tag).or_default() += 1;
            }
        }
    }
    v.categories = categories.into_iter().collect();
    v.tags = tags.into_iter().collect();
    v.tags.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    v.config.templates = organize::library(db)?
        .templates
        .into_iter()
        .filter(|t| types.contains_key(&t.id))
        .collect();
    v.types = types.into_iter().collect();
    Ok(v)
}
pub(super) fn list(db: &Connection, query: Query) -> Result<View> {
    if query.mode == Mode::Directory {
        return directory(db, query);
    }
    ensure!(
        [
            &query.category,
            &query.kind,
            &query.source,
            &query.tag,
            &query.text
        ]
        .iter()
        .all(|s| s.len() <= 4096),
        "筛选条件过长"
    );
    ensure!(
        query.from.zip(query.until).is_none_or(|(a, b)| a < b),
        "日期范围无效"
    );
    let mut v = View {
        query,
        config: organize::library(db)?,
        ..Default::default()
    };
    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    for s in v.config.spaces.keys() {
        categories.insert(s.clone(), 0);
    }
    categories.insert("收件箱".into(), 0);
    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    let q = &v.query;
    let timeline_mode = matches!(q.mode, Mode::Timeline | Mode::Topic(_) | Mode::History);
    let text = q.text.trim().to_lowercase();
    let mut stmt = db.prepare(
        "SELECT e.id,e.head,e.published,r.title,r.category,r.tags,e.source,e.reference,
      e.review,e.private,e.favorite,e.paused,e.archived,e.trashed,e.updated_at,substr(r.body,1,180),first.created_at,
      (first.created_at BETWEEN unixepoch()-86400 AND unixepoch() AND e.source NOT LIKE 'AI 会话%' AND e.source NOT LIKE 'Jira-%' AND e.source NOT LIKE 'Confluence-%' AND NOT (e.trashed OR e.archived)),
      CASE WHEN ?5='' THEN 0 ELSE instr(lower(r.body),?5)>0 END
      FROM entries e JOIN revisions r ON r.id=e.id AND r.version=e.head
      JOIN revisions first ON e.id=first.id AND first.version=1
      WHERE e.trashed=?1 AND (?2 OR e.archived=?3) AND (NOT ?4 OR NOT e.private)",
    )?;
    let mut query_rows = stmt.query(params![
        q.filter == Filter::Trash,
        timeline_mode || q.filter == Filter::Trash,
        q.filter == Filter::Archived,
        q.public_only || matches!(q.mode, Mode::Similar(_)),
        text
    ])?;
    let mut rows = vec![];
    while let Some(raw_row) = query_rows.next()? {
        let body_match: bool = raw_row.get(18)?;
        let item = row(raw_row)?;
        let c = &item.card;
        let name = source_name(&c.source);
        let cat = path(&c.category);
        if !matches(c, q.filter)
            || (!q.category.is_empty() && !below(cat, &q.category))
            || (!q.tag.is_empty() && !c.tags.contains(&q.tag))
            || (!q.kind.is_empty() && q.kind != item.kind)
            || (!q.source.is_empty() && q.source != name)
            || (!text.is_empty()
                && !body_match
                && ![&c.title, &c.summary, &c.category, &c.source, &c.reference]
                    .into_iter()
                    .chain(c.tags.iter())
                    .any(|s| s.to_lowercase().contains(&text)))
            || (q.mode != Mode::Timeline
                && !in_range(
                    q,
                    if q.mode == Mode::Recent {
                        item.captured
                    } else {
                        c.updated_at
                    },
                ))
            || (q.mode == Mode::Pending
                && space(cat) != "收件箱"
                && !(matches!(cat, "本地资料" | "图片" | "快速收录")
                    && !c.tags.iter().any(|t| t.starts_with("类型:")))
                && !c.tags.iter().any(|t| t == "AI待处理" || t == "ai:pending"))
        {
            continue;
        }
        // Post-filter facet counts so sidebar numbers reflect the active filter set.
        count_path(&mut categories, cat);
        *types.entry(item.kind.clone()).or_default() += 1;
        *sources.entry(name).or_default() += 1;
        for tag in &c.tags {
            if !tag.starts_with("类型:") && !tag.starts_with("发生时间:") {
                *tags.entry(tag.clone()).or_default() += 1;
            }
        }
        rows.push(item);
    }
    v.categories = categories.into_iter().collect();
    v.types = types.into_iter().collect();
    v.sources = sources.into_iter().collect();
    v.tags = tags.into_iter().collect();
    v.tags.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    // In particular do not disclose private titles via a non-private neighbor.
    v.edges = relations::links(db, &rows)?;
    v.disagreements = relations::disagreements(db, &rows)?;
    let replaced: BTreeSet<_> = v
        .edges
        .iter()
        .filter(|e| e.relation == Relation::Replaces)
        .map(|e| e.target.0)
        .collect();
    for row in &mut rows {
        row.replaced = replaced.contains(&row.card.id);
    }
    if let Mode::Topic(id) | Mode::Similar(id) = q.mode {
        v.anchor = rows
            .iter()
            .find(|r| r.card.id == id)
            .map(|r| ((id, r.card.version), r.card.title.clone()));
    }
    match q.mode {
        Mode::Timeline => {
            timeline(db, &mut v, &rows)?;
            return Ok(v);
        }
        Mode::Topic(id) => {
            let reached = relations::neighborhood(id, &v.edges);
            rows.retain(|r| reached.contains(&r.card.id));
            rows.sort_by_key(|r| (r.captured, r.card.id));
        }
        Mode::Recent => {
            rows.sort_by_key(|r| std::cmp::Reverse((r.card.updated_at, r.captured, r.card.id)));
            rows.truncate(100);
        }
        Mode::Similar(id) => rank(db, &mut rows, id)?,
        Mode::Duplicates => duplicates(db, &mut rows)?,
        Mode::History => rows.retain(|r| {
            r.replaced || (r.card.source == "AI 会话" && (r.card.paused || r.card.archived))
        }),
        Mode::Missing => {
            let ids = missing(db)?;
            rows.retain(|r| ids.contains(&r.card.id));
        }
        Mode::Invalid => rows.retain(invalid),
        Mode::Conflicts => {
            let relevant: HashSet<_> = v
                .edges
                .iter()
                .filter(|e| e.relation == Relation::Conflict)
                .flat_map(|e| [e.source.0, e.target.0])
                .collect();
            let mut relevant = relevant;
            relevant.extend(v.disagreements.iter().flat_map(|d| [d.a.0, d.b.0]));
            rows.retain(|r| relevant.contains(&r.card.id));
        }
        _ => {
            rows.sort_by_key(|r| std::cmp::Reverse((r.card.favorite, r.card.updated_at, r.card.id)))
        }
    }
    v.total = rows.len();
    v.query.offset = valid_offset(v.query.offset, v.total);
    v.rows = rows
        .into_iter()
        .skip(v.query.offset)
        .take(PAGE_SIZE)
        .collect();
    let mut count = db.prepare(
        "SELECT COUNT(*) FROM (
        SELECT turn FROM citations WHERE id=?1 UNION SELECT turn FROM context_sources WHERE id=?1
        ) refs JOIN active_turns t ON t.seq=refs.turn",
    )?;
    for row in &mut v.rows {
        row.affected_turns = count.query_row([row.card.id], |r| r.get(0))?;
    }
    let visible: HashSet<_> = v.rows.iter().map(|r| r.card.id).collect();
    v.disagreements
        .retain(|d| visible.contains(&d.a.0) || visible.contains(&d.b.0));
    v.edges
        .retain(|e| visible.contains(&e.source.0) || visible.contains(&e.target.0));
    Ok(v)
}
