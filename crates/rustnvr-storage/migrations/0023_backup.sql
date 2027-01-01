-- What each backup job has sent (local size, start of a segment), and the
-- deletions it still has to make on its destination.
CREATE TABLE backup_files (
    job TEXT NOT NULL,
    path TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    start_ms INTEGER,
    sent_ms INTEGER NOT NULL,
    PRIMARY KEY (job, path)
) WITHOUT ROWID;

CREATE TABLE backup_pending_deletes (
    job TEXT NOT NULL,
    path TEXT NOT NULL,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (job, path)
) WITHOUT ROWID;
