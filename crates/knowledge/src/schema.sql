PRAGMA foreign_keys = ON;
PRAGMA secure_delete = ON;
PRAGMA busy_timeout = 3000;
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY,
    head INTEGER NOT NULL DEFAULT 1,
    published INTEGER,
    source TEXT NOT NULL, reference TEXT NOT NULL, source_key TEXT UNIQUE,
    source_hash BLOB, modified INTEGER NOT NULL DEFAULT 0,
    review INTEGER NOT NULL DEFAULT 1,
    private INTEGER NOT NULL, favorite INTEGER NOT NULL DEFAULT 0,
    paused INTEGER NOT NULL DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0,
    trashed INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS revisions (
    id INTEGER REFERENCES entries(id),
    version INTEGER NOT NULL,
    title TEXT NOT NULL, body TEXT NOT NULL, category TEXT NOT NULL, tags TEXT NOT NULL,
    digest BLOB NOT NULL, sensitive INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(id,version)
);
CREATE INDEX IF NOT EXISTS by_digest ON revisions(digest);
CREATE TABLE IF NOT EXISTS events (
    id INTEGER NOT NULL REFERENCES entries(id),
    version INTEGER NOT NULL, label TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS by_entry ON events(id);
CREATE VIEW IF NOT EXISTS eligible AS
    SELECT e.* FROM entries e JOIN revisions r ON e.id=r.id AND e.published=r.version
    WHERE NOT (e.private OR e.paused OR e.trashed OR e.archived OR r.sensitive);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks USING fts5(
    title, labels, terms, passage UNINDEXED, entry UNINDEXED, version UNINDEXED
);
-- Vectors contain no second copy of the document or of the provider settings.
CREATE TABLE IF NOT EXISTS vectors (
    model BLOB NOT NULL,
    id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    start INTEGER NOT NULL,
    embedding BLOB NOT NULL,
    PRIMARY KEY(model,id,version,start),
    FOREIGN KEY(id,version) REFERENCES revisions(id,version)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS vectors_by_entry ON vectors(id);
CREATE TRIGGER IF NOT EXISTS invalidate_vectors
AFTER UPDATE OF private, paused, archived, trashed, published ON entries
WHEN NEW.private OR NEW.paused OR NEW.archived OR NEW.trashed
     OR NEW.published IS NOT OLD.published
BEGIN
    DELETE FROM vectors WHERE id=NEW.id;
END;
-- Purge superseded, non-eligible, or deleted FTS rows. write::change re-indexes on Resume.
CREATE TRIGGER IF NOT EXISTS invalidate_chunks_status
AFTER UPDATE OF private, paused, archived, trashed ON entries
WHEN NEW.private OR NEW.paused OR NEW.archived OR NEW.trashed
BEGIN
    DELETE FROM chunks WHERE entry=NEW.id;
    DELETE FROM kb_chunks WHERE id=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS invalidate_chunks_published
AFTER UPDATE OF published ON entries
WHEN NEW.published IS NOT OLD.published
BEGIN
    DELETE FROM chunks WHERE entry=NEW.id AND (NEW.published IS NULL OR version != NEW.published);
    DELETE FROM kb_chunks WHERE id=NEW.id AND (NEW.published IS NULL OR version != NEW.published);
END;
CREATE TRIGGER IF NOT EXISTS invalidate_chunks_delete
AFTER DELETE ON entries
BEGIN
    DELETE FROM chunks WHERE entry=OLD.id;
    DELETE FROM kb_chunks WHERE id=OLD.id;
END;
CREATE TABLE IF NOT EXISTS chats (
    id INTEGER PRIMARY KEY,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS turns (
    seq INTEGER PRIMARY KEY,
    chat INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    question TEXT NOT NULL, answer TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS by_chat ON turns(chat,seq);
CREATE TABLE IF NOT EXISTS citations (
    turn INTEGER NOT NULL REFERENCES turns(seq) ON DELETE CASCADE,
    id INTEGER NOT NULL, version INTEGER NOT NULL, excerpt TEXT NOT NULL,
    FOREIGN KEY(id,version) REFERENCES revisions(id,version)
);
CREATE INDEX IF NOT EXISTS by_turn ON citations(turn);
CREATE INDEX IF NOT EXISTS by_source ON citations(id);

CREATE TABLE IF NOT EXISTS retired_turns (
    seq INTEGER PRIMARY KEY REFERENCES turns(seq) ON DELETE CASCADE
);
CREATE VIEW IF NOT EXISTS active_turns AS
    SELECT t.* FROM turns t WHERE t.seq NOT IN (SELECT seq FROM retired_turns) AND NOT EXISTS (
        SELECT 1 FROM citations c LEFT JOIN eligible e
        ON e.id=c.id AND e.published=c.version
        WHERE c.turn=t.seq AND e.id IS NULL
    );

CREATE TABLE IF NOT EXISTS native_settings (id INTEGER PRIMARY KEY CHECK(id=1),paused INTEGER NOT NULL DEFAULT 0);
INSERT OR IGNORE INTO native_settings(id) VALUES(1);
CREATE TABLE IF NOT EXISTS chat_names (chat INTEGER PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS context_sources(turn INTEGER REFERENCES turns(seq) ON DELETE CASCADE, id INTEGER, version INTEGER, PRIMARY KEY(turn,id,version));
CREATE INDEX IF NOT EXISTS context_source_entry ON context_sources(id);

-- Owner display only. Retired evidence is never eligible for model context.
CREATE VIEW IF NOT EXISTS local_turns AS
SELECT t.*, a.seq IS NULL AS retired FROM turns t
LEFT JOIN active_turns a ON a.seq=t.seq
WHERE a.seq IS NOT NULL OR NOT EXISTS (
 SELECT 1 FROM (
    SELECT turn,id,version FROM citations UNION ALL SELECT turn,id,version FROM context_sources
 ) c LEFT JOIN entries e ON e.id=c.id
 LEFT JOIN revisions r ON r.id=c.id AND r.version=c.version
 WHERE c.turn=t.seq AND (r.id IS NULL OR e.private OR e.trashed OR e.archived OR r.sensitive)
);

CREATE TABLE IF NOT EXISTS chat_memory(
    chat INTEGER PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE,
    prefix BLOB NOT NULL, summary TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS kb_revision_info(
    id INTEGER NOT NULL, version INTEGER NOT NULL, issue_key TEXT,
    raw_start INTEGER NOT NULL DEFAULT 0 CHECK(raw_start >= 0),
    source_kind TEXT NOT NULL CHECK(source_kind IN ('original','mixed','generated','link','unknown')),
    PRIMARY KEY(id,version),
    FOREIGN KEY(id,version) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS kb_issue_key ON kb_revision_info(issue_key)
    WHERE issue_key IS NOT NULL;

CREATE TABLE IF NOT EXISTS kb_citation_pos(
    turn INTEGER NOT NULL REFERENCES turns(seq) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal > 0),
    id INTEGER NOT NULL, version INTEGER NOT NULL, revision_digest BLOB NOT NULL,
    lo INTEGER NOT NULL CHECK(lo >= 0), hi INTEGER NOT NULL CHECK(hi > lo),
    PRIMARY KEY(turn,ordinal),
    FOREIGN KEY(id,version) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS kb_segments(
 id INTEGER NOT NULL,version INTEGER NOT NULL,rule_rev INTEGER NOT NULL,
 ordinal INTEGER NOT NULL,lo INTEGER NOT NULL,hi INTEGER NOT NULL,label TEXT NOT NULL,
 PRIMARY KEY(id,version,rule_rev,ordinal),
 FOREIGN KEY(id,version) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kb_chunks(
 chunk INTEGER PRIMARY KEY,id INTEGER NOT NULL,version INTEGER NOT NULL,
 lo INTEGER NOT NULL,hi INTEGER NOT NULL,label TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS kb_chunks_entry ON kb_chunks(id);
