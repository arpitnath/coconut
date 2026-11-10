CREATE TABLE review_sessions (
    pr TEXT PRIMARY KEY NOT NULL,
    owner TEXT NOT NULL,
    repo TEXT NOT NULL,
    number BIGINT NOT NULL,
    title TEXT NOT NULL,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    base_ref TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    base_sha TEXT NOT NULL,
    prev_head_sha TEXT,
    worktree TEXT NOT NULL,
    last_active TIMESTAMP NOT NULL
);

CREATE TABLE review_commits (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    sha TEXT NOT NULL,
    subject TEXT NOT NULL,
    author TEXT NOT NULL,
    parents TEXT NOT NULL,
    PRIMARY KEY (pr, sha)
);

CREATE TABLE review_files (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    path TEXT NOT NULL,
    old_path TEXT,
    status TEXT NOT NULL,
    adds INTEGER NOT NULL,
    dels INTEGER NOT NULL,
    old_blob TEXT NOT NULL,
    new_blob TEXT NOT NULL,
    kind TEXT NOT NULL,
    ws_only BOOLEAN NOT NULL,
    changed_since BOOLEAN NOT NULL,
    PRIMARY KEY (pr, path)
);

CREATE TABLE review_chunks (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    sha TEXT NOT NULL,
    path TEXT NOT NULL,
    status TEXT NOT NULL,
    adds INTEGER NOT NULL,
    dels INTEGER NOT NULL,
    verdict TEXT NOT NULL,
    PRIMARY KEY (pr, sha, path)
);

CREATE TABLE review_read_files (
    pr TEXT NOT NULL REFERENCES review_sessions(pr) ON DELETE CASCADE,
    path TEXT NOT NULL,
    old_blob TEXT NOT NULL,
    new_blob TEXT NOT NULL,
    PRIMARY KEY (pr, path)
);
