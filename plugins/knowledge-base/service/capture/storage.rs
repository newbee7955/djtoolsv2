use super::*;
use std::fs;
const MARKER: &str = ".doujiao2-library";
fn allowed(folder: &Path, root: &Path) -> Result<Vec<fs::File>> {
    dj_workspace::external(folder, root)?;
    let marker = folder.join(MARKER);
    safe_source(&marker)?;
    session::pinned_local(&marker, false)
}
fn verify(path: &Path, root: &Path) -> Result<()> {
    let _held = allowed(path, root)?;
    for leaf in [
        MARKER,
        "knowledge.sqlite3",
        "knowledge.sqlite3-wal",
        "knowledge.sqlite3-shm",
        "knowledge.sqlite3-journal",
    ] {
        let p = path.join(leaf);
        if leaf == MARKER || leaf == "knowledge.sqlite3" || fs::symlink_metadata(&p).is_ok() {
            session::pinned_local(&p, true)?;
        }
    }
    ensure!(
        fs::read(path.join(MARKER))? == b"doujiao-native-v2\n",
        "该目录不是豆角 2.0 知识库"
    );
    Ok(())
}
pub(crate) fn home(root: &Path) -> Result<PathBuf> {
    let override_path: Option<PathBuf> = crate::vault::load(&root.join("kb-location.dat"))?;
    if let Some(path) = override_path {
        verify(&path, root)?;
        Ok(path)
    } else {
        Ok(root.to_path_buf())
    }
}
pub(super) fn select(
    root: &Path,
    old: &Path,
    folder: Option<&str>,
    existing: bool,
    migrate: bool,
) -> Result<PathBuf> {
    let Some(folder) = folder else {
        return Ok(root.to_owned());
    };
    let path = PathBuf::from(folder);
    let _pins = allowed(&path, root)?;
    if existing {
        verify(&path, root)?;
        let db = Connection::open_with_flags(
            path.join("knowledge.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.prepare("SELECT id,head,published FROM entries LIMIT 0")
            .context("无法验证库结构")?;
    } else {
        ensure!(
            fs::read_dir(&path)?.next().is_none(),
            "请使用新的空文件夹，已有豆角 2.0 目录请选择打开已有库"
        );
        if migrate {
            let db = Connection::open(old.join("knowledge.sqlite3"))?;
            db.execute(
                "VACUUM INTO ?1",
                [path
                    .join("knowledge.sqlite3")
                    .to_str()
                    .context("目标路径无效")?],
            )?;
            let assets = old.join("assets");
            if assets.is_dir() {
                let _pins = session::pinned_local(&assets.join("probe"), false)?;
                fs::create_dir(path.join("assets"))?;
                for e in fs::read_dir(&assets)? {
                    let e = e?;
                    let name = e.file_name();
                    if !e.file_type()?.is_file()
                        || !name.to_string_lossy().split('.').next().is_some_and(|s| {
                            s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
                        })
                    {
                        continue;
                    }
                    let mut from = session::pinned_local(&e.path(), true)?
                        .pop()
                        .context("附件不可读")?;
                    let mut to = fs::File::create_new(path.join("assets").join(name))?;
                    std::io::copy(&mut from, &mut to)?;
                }
            }
        }
        Knowledge::open(&path)?;
        use std::io::Write;
        fs::File::create_new(path.join(MARKER))?.write_all(b"doujiao-native-v2\n")?;
    }
    Ok(path)
}
pub(super) fn snapshot(root: &Path, db: &Connection, target: &str) -> Result<usize> {
    let dir = Path::new(target);
    let _pins = allowed(dir, root)?;
    let dest = dir.join(format!(
        "豆角知识库-{}-{:04x}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        rand::random::<u16>()
    ));
    fs::create_dir(&dest)?;
    let _hold = session::pinned_local(&dest.join("probe"), false)?;
    let mut q=db.prepare("SELECT e.id,r.title,r.body,r.category,r.tags FROM eligible e JOIN revisions r ON e.id=r.id AND e.published=r.version ORDER BY e.id")?;
    let mut rows = q.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        use std::io::Write;
        let (id, title, body, category, tags): (i64, String, String, String, String) = (
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        );
        let stem = title
            .chars()
            .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
            .take(50)
            .collect::<String>();
        let tag_list: Vec<&str> = tags
            .lines()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        let mut file = fs::File::create_new(dest.join(format!("{id}-{stem}.md")))?;
        write!(
            file,
            "---\ntitle: {}\ncategory: {}\ntags: {}\n---\n\n{body}\n",
            serde_json::to_string(&title)?,
            serde_json::to_string(&category)?,
            serde_json::to_string(&tag_list)?
        )?;
        count += 1;
    }
    Ok(count)
}
