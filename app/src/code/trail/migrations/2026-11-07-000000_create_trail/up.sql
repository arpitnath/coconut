CREATE TABLE turns (
    turn_id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL,
    agent TEXT NOT NULL,
    prompt TEXT NOT NULL,
    started TIMESTAMP NOT NULL,
    ended TIMESTAMP NOT NULL,
    repo_root TEXT NOT NULL,
    transcript_path TEXT
);

CREATE TABLE turn_files (
    turn_id TEXT NOT NULL REFERENCES turns(turn_id),
    path TEXT NOT NULL,
    before_hash TEXT,
    after_hash TEXT NOT NULL,
    PRIMARY KEY (turn_id, path)
);

CREATE INDEX turn_files_path ON turn_files(path);

CREATE TABLE objects (
    hash TEXT PRIMARY KEY NOT NULL,
    size BIGINT NOT NULL,
    bytes BLOB NOT NULL
);
