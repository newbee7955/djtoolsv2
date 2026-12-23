CREATE TABLE IF NOT EXISTS record_spaces(
    name TEXT PRIMARY KEY, private INTEGER NOT NULL
);
-- The first space is inserted once. Removing a default space must persist.
INSERT OR IGNORE INTO record_spaces(name,private)
SELECT column1,0 FROM (VALUES('开发'),('工作'),('生活'))
WHERE NOT EXISTS (SELECT 1 FROM record_spaces);
CREATE TABLE IF NOT EXISTS record_types(
    id TEXT PRIMARY KEY, template TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS record_generated(
    id INTEGER NOT NULL, version INTEGER NOT NULL, prefix INTEGER NOT NULL,
    PRIMARY KEY(id,version), FOREIGN KEY(id,version) REFERENCES revisions(id,version)
);
CREATE TABLE IF NOT EXISTS record_links(
    src INTEGER REFERENCES entries(id), dst INTEGER REFERENCES entries(id),
    relation TEXT NOT NULL, PRIMARY KEY(src,dst), CHECK (src != dst)
);
-- Both original revisions remain immutable. Only the target head and pair change.
CREATE TABLE IF NOT EXISTS record_merges(
    src INTEGER, dst INTEGER, source_head INTEGER, target_head INTEGER,
    merged INTEGER, review INTEGER, modified INTEGER, prior_src INTEGER, prior_kind TEXT,
    last_event INTEGER, PRIMARY KEY(src,dst)
);
CREATE INDEX IF NOT EXISTS record_link_target ON record_links(dst);
CREATE UNIQUE INDEX IF NOT EXISTS one_replacement ON record_links(dst) WHERE relation='replaces';
-- Every capture path uses revisions. Enforce a private space before eligibility,
-- including imported documents created outside the records panel.
CREATE TRIGGER IF NOT EXISTS record_private_space
AFTER UPDATE OF head ON entries
WHEN NOT NEW.private AND (OLD.head!=NEW.head OR NOT EXISTS (SELECT 1 FROM events WHERE id=NEW.id)) AND EXISTS(
    SELECT 1 FROM revisions r JOIN record_spaces s
        ON (r.category=s.name OR substr(r.category,1,length(s.name)+1)=s.name||'/')
    WHERE r.id=NEW.id AND r.version=NEW.head AND s.private
)
BEGIN
    UPDATE entries SET private=1,paused=paused OR published IS NOT NULL WHERE id=NEW.id;
    INSERT OR IGNORE INTO retired_turns(seq) SELECT turn FROM citations WHERE id=NEW.id;
END;
-- A revision can only resume after explicitly unlinking its replacement.
CREATE TRIGGER IF NOT EXISTS record_guard_replaced
BEFORE UPDATE OF paused,published ON entries
WHEN NOT NEW.paused AND NEW.published IS NOT NULL
 AND EXISTS(SELECT 1 FROM record_links WHERE dst=NEW.id AND relation='replaces')
BEGIN SELECT RAISE(ABORT,'请先在主题演变中解除取代关系'); END;

CREATE TABLE IF NOT EXISTS kb_disagreement(
    a INTEGER NOT NULL, av INTEGER NOT NULL, b INTEGER NOT NULL, bv INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(a,av,b,bv), CHECK(a < b),
    FOREIGN KEY(a,av) REFERENCES revisions(id,version) ON DELETE CASCADE,
    FOREIGN KEY(b,bv) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
