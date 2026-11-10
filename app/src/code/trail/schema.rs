diesel::table! {
    turns (turn_id) {
        turn_id -> Text,
        session_id -> Text,
        agent -> Text,
        prompt -> Text,
        started -> TimestamptzSqlite,
        ended -> TimestamptzSqlite,
        repo_root -> Text,
        transcript_path -> Nullable<Text>,
    }
}

diesel::table! {
    turn_files (turn_id, path) {
        turn_id -> Text,
        path -> Text,
        before_hash -> Nullable<Text>,
        after_hash -> Text,
    }
}

diesel::table! {
    objects (hash) {
        hash -> Text,
        size -> BigInt,
        bytes -> Binary,
    }
}

diesel::table! {
    review_sessions (pr) {
        pr -> Text,
        owner -> Text,
        repo -> Text,
        number -> BigInt,
        title -> Text,
        author -> Text,
        body -> Text,
        base_ref -> Text,
        head_sha -> Text,
        base_sha -> Text,
        prev_head_sha -> Nullable<Text>,
        worktree -> Text,
        last_active -> TimestamptzSqlite,
    }
}

diesel::table! {
    review_commits (pr, sha) {
        pr -> Text,
        position -> Integer,
        sha -> Text,
        subject -> Text,
        author -> Text,
        parents -> Text,
    }
}

diesel::table! {
    review_files (pr, path) {
        pr -> Text,
        path -> Text,
        old_path -> Nullable<Text>,
        status -> Text,
        adds -> Integer,
        dels -> Integer,
        old_blob -> Text,
        new_blob -> Text,
        kind -> Text,
        ws_only -> Bool,
        changed_since -> Bool,
    }
}

diesel::table! {
    review_chunks (pr, sha, path) {
        pr -> Text,
        position -> Integer,
        sha -> Text,
        path -> Text,
        status -> Text,
        adds -> Integer,
        dels -> Integer,
        verdict -> Text,
    }
}

diesel::table! {
    review_read_files (pr, path) {
        pr -> Text,
        path -> Text,
        old_blob -> Text,
        new_blob -> Text,
    }
}

diesel::table! {
    review_doubts (pr, id) {
        pr -> Text,
        id -> Text,
        path -> Text,
        line_start -> Integer,
        line_end -> Integer,
        question -> Text,
        snippet -> Text,
        answer -> Text,
        session_id -> Nullable<Text>,
        marker -> Text,
        title -> Text,
        done -> Bool,
        resolved -> Bool,
        seen -> Bool,
        head_sha -> Text,
        at -> TimestamptzSqlite,
    }
}

diesel::table! {
    review_entries (pr, entry_id) {
        pr -> Text,
        entry_id -> Text,
        author_kind -> Text,
        author_name -> Text,
        session_id -> Nullable<Text>,
        created -> TimestamptzSqlite,
        path -> Text,
        line_start -> Integer,
        line_end -> Integer,
        head_sha -> Text,
        body -> Text,
        target -> Text,
        reply_to -> Nullable<Text>,
        resolved -> Bool,
    }
}

diesel::joinable!(turn_files -> turns (turn_id));

diesel::allow_tables_to_appear_in_same_query!(turns, turn_files, objects);
