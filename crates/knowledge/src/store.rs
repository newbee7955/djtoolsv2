use super::*;
use rusqlite::{params, Row};

const COLUMNS: &str =
    "e.id,r.version,e.published,r.title,CASE WHEN ?1 THEN r.body ELSE '' END,
 substr(r.body,1,200),r.category,r.tags,e.source,e.reference,e.review,e.private,e.favorite,
 e.paused,e.archived,e.trashed,e.updated_at";

pub(super) fn card(r: &Row<'_>) -> rusqlite::Result<Card> {
    Ok(Card {
        id: r.get(0)?,
        version: r.get(1)?,
        published: r.get(2)?,
        title: r.get(3)?,
        body: r.get(4)?,
        summary: r.get(5)?,
        category: r.get(6)?,
        tags: r.get::<_, String>(7)?.lines().map(String::from).collect(),
        source: r.get(8)?,
        reference: r.get(9)?,
        review: r.get(10)?,
        private: r.get(11)?,
        favorite: r.get(12)?,
        paused: r.get(13)?,
        archived: r.get(14)?,
        trashed: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

pub fn public(db: &Connection, id: i64, version: i64, full: bool) -> Result<Card> {
    let mut item = eligible_card(db, id, version, full)?;
    item.review = false;
    item.source.clear();
    item.reference.clear();
    Ok(item)
}
pub(super) fn eligible_card(db: &Connection, id: i64, version: i64, full: bool) -> Result<Card> {
    let mut item=db.query_row(&format!("SELECT {COLUMNS} FROM eligible e JOIN revisions r ON r.id=e.id AND r.version=e.published WHERE e.id=?2 AND e.published=?3"),
        params![full,id,version],card).map_err(|_|anyhow::anyhow!("引用已失效或无权使用此版本"))?;
    item.review = false;
    Ok(item)
}

pub fn owner(db: &Connection, id: i64, version: Option<i64>) -> Result<Card> {
    Ok(db.query_row(&format!("SELECT {COLUMNS} FROM entries e JOIN revisions r ON r.id=e.id AND r.version=coalesce(?3,e.head) WHERE e.id=?2"),params![true,id,version],card)?)
}

pub fn detail(db: &Connection, id: i64, version: Option<i64>) -> Result<View> {
    let selected = Some(owner(db, id, version)?);
    let versions=db.prepare("SELECT version,title,created_at FROM revisions WHERE id=? ORDER BY version DESC LIMIT 100")?
      .query_map([id],|r| Ok(Version {version:r.get(0)?, title:r.get(1)?, created_at:r.get(2)?}))?
      .collect::<rusqlite::Result<_>>()?;
    Ok(View {
        selected,
        historical: version.is_some(),
        versions,
        timeline: events(db, Some(id))?,
        ..Default::default()
    })
}

fn events(db: &Connection, id: Option<i64>) -> Result<Vec<Event>> {
    let events=db.prepare("SELECT id,version,label,created_at FROM events WHERE ?1 IS NULL OR id=?1 ORDER BY rowid DESC LIMIT 100")?
      .query_map([id],|r| Ok(Event{id:r.get(0)?,version:r.get(1)?,label:r.get(2)?,created_at:r.get(3)?}))?
      .collect::<rusqlite::Result<_>>()?;
    Ok(events)
}

pub fn list(db: &Connection, filter: Filter, query: &str, offset: usize) -> Result<View> {
    ensure!(
        query.len() <= 4096 && offset <= i64::MAX as usize,
        "检索条件过长"
    );
    let query = query.trim();
    if filter == Filter::Search && !query.is_empty() {
        return scope::find(db, query, offset, PAGE_SIZE, None, &Facets::default());
    }
    // Owner filters can narrow metadata while browsing. Content search exclusively
    // operates on published, eligible revisions.
    let condition = match filter {
        Filter::All => "1",
        Filter::Review => "e.review",
        Filter::Draft => "NOT e.review AND e.head IS NOT e.published",
        Filter::Published | Filter::Search => "1",
        Filter::Paused => "e.paused",
        Filter::Private => "e.private",
        Filter::Favorite => "e.favorite",
        Filter::Archived => "e.archived AND NOT e.trashed",
        Filter::Trash => "e.trashed",
    };
    let published = matches!(filter, Filter::Published | Filter::Search);
    let scope = if published {
        "eligible e JOIN revisions r ON e.id=r.id AND e.published=r.version"
    } else {
        "entries e JOIN revisions r ON e.id=r.id AND e.head=r.version"
    };
    let active = if matches!(filter, Filter::Trash | Filter::Archived) {
        "1"
    } else {
        "NOT (e.trashed OR e.archived)"
    };
    let terms: Vec<String> = query
        .split_whitespace()
        .take(12)
        .map(str::to_lowercase)
        .collect();
    let haystack = "lower(r.title||' '||r.category||' '||r.tags||' '||r.body)";
    let mut count_sql = String::new();
    let mut count_params: Vec<rusqlite::types::Value> = Vec::new();
    let mut list_sql = String::new();
    let mut list_params: Vec<rusqlite::types::Value> = vec![false.into()];
    for term in &terms {
        count_sql.push_str(&format!(
            " AND instr({haystack}, ?{})>0",
            count_params.len() + 1
        ));
        count_params.push(term.clone().into());
        list_sql.push_str(&format!(
            " AND instr({haystack}, ?{})>0",
            list_params.len() + 1
        ));
        list_params.push(term.clone().into());
    }
    let total = db.query_row(
        &format!("SELECT count(*) FROM {scope} WHERE {condition} AND {active}{count_sql}"),
        rusqlite::params_from_iter(count_params.iter()),
        |r| r.get(0),
    )?;
    let limit_idx = list_params.len() + 1;
    let offset_idx = list_params.len() + 2;
    list_params.push((PAGE_SIZE as i64).into());
    list_params.push((offset as i64).into());
    let mut cards: Vec<_> = db
        .prepare(&format!(
            "SELECT {COLUMNS} FROM {scope} WHERE {condition} AND {active}{list_sql} ORDER BY e.favorite DESC,e.updated_at DESC,e.id DESC LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        ))?
        .query_map(rusqlite::params_from_iter(list_params.iter()), card)?
        .collect::<rusqlite::Result<_>>()?;
    if published {
        for c in &mut cards {
            c.source.clear();
            c.reference.clear();
            c.review = false;
        }
        return Ok(View {
            cards,
            total,
            offset,
            ..Default::default()
        });
    }
    Ok(View {
        cards,
        total,
        offset,
        timeline: events(db, None)?,
        conversations: chat::list(db)?,
        ..Default::default()
    })
}
