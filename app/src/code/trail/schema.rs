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

diesel::joinable!(turn_files -> turns (turn_id));

diesel::allow_tables_to_appear_in_same_query!(turns, turn_files, objects);
