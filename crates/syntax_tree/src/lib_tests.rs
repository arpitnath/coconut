use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc;
use languages::language_by_filename;
use string_offset::{ByteOffset, CharOffset};
use warp_editor::content::buffer::{Buffer, BufferSnapshot};
use warp_editor::content::edit::PreciseDelta;
use warp_editor::content::text::IndentBehavior;
use warp_editor::content::version::BufferVersion;
use warp_util::standardized_path::StandardizedPath;
use warpui_core::App;
use warpui_core::color::ColorU;
use warpui_core::text::point::Point;

use crate::{ColorMap, DecorationLayer, DecorationStateEvent, SyntaxTreeState};

fn color_map() -> ColorMap {
    let c = ColorU::black();
    ColorMap {
        keyword_color: c,
        function_color: c,
        string_color: c,
        type_color: c,
        number_color: c,
        comment_color: c,
        property_color: c,
        tag_color: c,
        punctuation_color: c,
        variable_color: None,
    }
}

/// An ASCII insertion of `len` bytes at 0-indexed byte `at` on the first line.
fn insert_delta(at: usize, len: usize) -> PreciseDelta {
    let point = Point {
        row: 1,
        column: at as u32,
    };
    PreciseDelta {
        replaced_range: CharOffset::from(at + 1)..CharOffset::from(at + 1),
        replaced_points: point..point,
        replaced_byte_range: ByteOffset::from(at + 1)..ByteOffset::from(at + 1),
        new_byte_length: len,
        new_end_point: Point {
            row: 1,
            column: (at + len) as u32,
        },
        resolved_range: CharOffset::from(at + 1)..CharOffset::from(at + len + 1),
    }
}

#[test]
fn rapid_edits_keep_one_parse_in_flight_and_end_on_final_text() {
    App::test((), |mut app| async move {
        let language = language_by_filename(&StandardizedPath::try_new("/test.rs").unwrap())
            .expect("rust language");
        let buffer = app.add_model(|_| Buffer::new(Box::new(|_, _| IndentBehavior::Ignore)));
        let v0 = BufferVersion::new();
        let state = app.add_model(|_| {
            let mut state = SyntaxTreeState::new(buffer.downgrade(), v0, color_map());
            state.set_language(language);
            state.sync_parse_budget = Duration::ZERO;
            state
        });

        let (tx, mut rx) = mpsc::unbounded();
        app.update(|ctx| {
            ctx.subscribe_to_model(&state, move |_, event, _| {
                let DecorationStateEvent::DecorationUpdated { version } = event;
                let _ = tx.unbounded_send(*version);
            })
        });

        state.update(&mut app, |state, ctx| {
            state.update_internal_state_with_delta(
                &[],
                v0,
                BufferSnapshot::from_plain_text("fn a() {}"),
                ctx,
            );
            assert_eq!(state.parse_in_flight, Some(v0));
        });
        assert_eq!(rx.next().await, Some(v0));

        let (v1, v2) = (BufferVersion::new(), BufferVersion::new());
        state.update(&mut app, |state, ctx| {
            state.update_internal_state_with_delta(
                &[insert_delta(4, 1)],
                v1,
                BufferSnapshot::from_plain_text("fn ab() {}"),
                ctx,
            );
            state.update_internal_state_with_delta(
                &[insert_delta(5, 1)],
                v2,
                BufferSnapshot::from_plain_text("fn abc() {}"),
                ctx,
            );
            assert_eq!(state.parse_in_flight, Some(v1));
            assert!(state.pending_parse.is_some());
        });

        assert_eq!(rx.next().await, Some(v1));
        assert_eq!(rx.next().await, Some(v2));

        state.read(&app, |state, _| {
            assert_eq!(state.parse_in_flight, None);
            assert!(state.pending_parse.is_none());
            let trees = state.syntax_tree.lock();
            let root = trees[&v2].root_node();
            assert!(!root.has_error());
            assert_eq!(root.end_byte(), "fn abc() {}".len());
            let name = root
                .child(0)
                .and_then(|item| item.child_by_field_name("name"))
                .expect("function name");
            assert_eq!(name.byte_range(), 3..6);
        });
    })
}

#[test]
fn small_edit_parses_synchronously() {
    App::test((), |mut app| async move {
        let language = language_by_filename(&StandardizedPath::try_new("/test.rs").unwrap())
            .expect("rust language");
        let buffer = app.add_model(|_| Buffer::new(Box::new(|_, _| IndentBehavior::Ignore)));
        let v0 = BufferVersion::new();
        let state = app.add_model(|_| {
            let mut state = SyntaxTreeState::new(buffer.downgrade(), v0, color_map());
            state.set_language(language);
            state
        });

        state.update(&mut app, |state, ctx| {
            state.update_internal_state_with_delta(
                &[],
                v0,
                BufferSnapshot::from_plain_text("fn a() {}"),
                ctx,
            );
            assert_eq!(state.parse_in_flight, None);
            assert!(state.syntax_tree.lock().contains_key(&v0));
        });
    })
}
