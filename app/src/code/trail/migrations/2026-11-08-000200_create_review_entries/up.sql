CREATE TABLE review_entries (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    entry_id TEXT NOT NULL,
    author_kind TEXT NOT NULL,
    author_name TEXT NOT NULL,
    session_id TEXT,
    created TIMESTAMP NOT NULL,
    path TEXT NOT NULL,
    line_start INTEGER NOT NULL,
    line_end INTEGER NOT NULL,
    head_sha TEXT NOT NULL,
    body TEXT NOT NULL,
    target TEXT NOT NULL,
    reply_to TEXT,
    resolved BOOLEAN NOT NULL,
    PRIMARY KEY (pr, entry_id)
);
