CREATE TABLE review_doubts (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    id TEXT NOT NULL,
    path TEXT NOT NULL,
    line_start INTEGER NOT NULL,
    line_end INTEGER NOT NULL,
    question TEXT NOT NULL,
    snippet TEXT NOT NULL,
    answer TEXT NOT NULL,
    session_id TEXT,
    marker TEXT NOT NULL,
    title TEXT NOT NULL,
    done BOOLEAN NOT NULL,
    resolved BOOLEAN NOT NULL,
    seen BOOLEAN NOT NULL,
    head_sha TEXT NOT NULL,
    at TIMESTAMP NOT NULL,
    PRIMARY KEY (pr, id)
);
