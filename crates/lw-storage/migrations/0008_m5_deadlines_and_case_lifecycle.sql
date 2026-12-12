ALTER TABLE deadlines ADD COLUMN title TEXT NOT NULL DEFAULT '硬期限';
ALTER TABLE deadlines ADD COLUMN status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','fulfilled','cancelled','superseded'));
ALTER TABLE deadlines ADD COLUMN resolution_note TEXT;
ALTER TABLE deadlines ADD COLUMN resolution_evidence TEXT;
ALTER TABLE deadlines ADD COLUMN resolved_at INTEGER;
ALTER TABLE deadlines ADD COLUMN acknowledged_at INTEGER;
ALTER TABLE deadlines ADD COLUMN snooze_reason TEXT;
ALTER TABLE deadlines ADD COLUMN snooze_until INTEGER;
UPDATE deadlines SET acknowledged_at=acked_at,status=CASE active WHEN 1 THEN 'active' ELSE 'superseded' END;
CREATE TABLE deadline_events(
 seq INTEGER PRIMARY KEY,deadline_id TEXT NOT NULL REFERENCES deadlines,revision INTEGER NOT NULL,
 kind TEXT NOT NULL,note TEXT NOT NULL,evidence TEXT,at_ms INTEGER NOT NULL
) STRICT;
INSERT INTO deadline_events(deadline_id,revision,kind,note,at_ms)
 SELECT id,revision,'历史知悉','待核实是否已履行',acked_at FROM deadlines WHERE acked_at IS NOT NULL;
CREATE TABLE case_lifecycle_events(
 seq INTEGER PRIMARY KEY,matter_id TEXT NOT NULL REFERENCES legal_matters,version INTEGER NOT NULL,
 kind TEXT NOT NULL,note TEXT NOT NULL,at_ms INTEGER NOT NULL
) STRICT;
ALTER TABLE work_items ADD COLUMN followup INTEGER NOT NULL DEFAULT 0 CHECK(followup IN(0,1));
UPDATE work_items SET followup=1 WHERE label LIKE '补材料 · %';
CREATE TRIGGER case_states BEFORE UPDATE OF state ON legal_matters WHEN NEW.state NOT IN ('open','closed','archived','voided')
 BEGIN SELECT RAISE(ABORT,'invalid matter state'); END;
CREATE TRIGGER deadline_keep BEFORE DELETE ON deadline_events BEGIN SELECT RAISE(ABORT,'history'); END;
CREATE TRIGGER deadline_pin BEFORE UPDATE ON deadline_events BEGIN SELECT RAISE(ABORT,'history'); END;
CREATE TRIGGER lifecycle_keep BEFORE DELETE ON case_lifecycle_events BEGIN SELECT RAISE(ABORT,'history'); END;
CREATE TRIGGER lifecycle_pin BEFORE UPDATE ON case_lifecycle_events BEGIN SELECT RAISE(ABORT,'history'); END;
PRAGMA user_version = 8;
