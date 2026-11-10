//! Completion menu state and the pure logic around it: which typed characters ask the server,
//! how items are filtered and ranked against the typed prefix, and what text accepting an item
//! inserts. Everything that needs buffer positions is left to the view, so this module is
//! testable with plain data.
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use fuzzy_match::scored::{Candidate, match_candidates};
use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, InsertTextFormat};
use string_offset::CharOffset;
use warp_core::ui::icons::Icon;

/// Rows shown at once; the list scrolls within this window as the selection moves.
pub const VISIBLE_ROWS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestId(u64);

/// A completion request the view asked its owner to send. The owner answers through
/// [`CompletionMenu::receive`] with the same id; stale answers are ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionRequest {
    pub id: RequestId,
    /// Where the word being completed starts; also the menu's anchor.
    pub anchor: CharOffset,
    pub cursor: CharOffset,
    /// The character just typed when it is one the server asked to be triggered on.
    pub trigger_character: Option<String>,
}

/// One item of one answer. A resolve that lands after the list was replaced is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolveKey {
    request: RequestId,
    index: usize,
}

#[derive(Debug, Default)]
pub struct CompletionMenu {
    next_id: u64,
    current: Option<CompletionRequest>,
    /// The typed prefix at the time `current` was sent.
    query_at_request: String,
    /// The typed prefix the visible list was last filtered with.
    query: String,
    items: Vec<CompletionItem>,
    /// The request `items` answer; differs from `current` while a re-query is in flight.
    items_request: Option<RequestId>,
    /// Indices into `items` already resolved, or whose resolve failed.
    resolved: HashSet<usize>,
    is_incomplete: bool,
    /// Results for `current` have arrived.
    loaded: bool,
    /// Each item's filter text prepared for matching, built once per answer.
    candidates: Vec<Candidate>,
    /// Indices into `items`, filtered and ranked for `query`.
    visible: Vec<usize>,
    /// Matched char indices in each visible item's filter text, parallel to `visible`.
    positions: Vec<Vec<usize>>,
    selected: usize,
    triggers: Vec<String>,
}

impl CompletionMenu {
    pub fn set_triggers(&mut self, triggers: Vec<String>) {
        self.triggers = triggers;
    }

    pub fn is_word_char(ch: char) -> bool {
        ch.is_alphanumeric() || ch == '_' || ch == '$'
    }

    /// A server-declared trigger character, such as `.` for TypeScript.
    pub fn is_trigger_char(&self, ch: char) -> bool {
        let mut buffer = [0; 4];
        let as_str: &str = ch.encode_utf8(&mut buffer);
        self.triggers.iter().any(|trigger| trigger == as_str)
    }

    /// A request is in flight or answered; the menu is tracking the text after `anchor`.
    pub fn is_active(&self) -> bool {
        self.current.is_some()
    }

    /// Results arrived and at least one matches, so there is something to draw.
    pub fn is_open(&self) -> bool {
        self.loaded && !self.visible.is_empty()
    }

    /// Results for the current request have arrived.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn anchor(&self) -> Option<CharOffset> {
        self.current.as_ref().map(|request| request.anchor)
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn begin_request(
        &mut self,
        anchor: CharOffset,
        cursor: CharOffset,
        query: String,
        trigger_character: Option<String>,
    ) -> CompletionRequest {
        self.next_id += 1;
        let request = CompletionRequest {
            id: RequestId(self.next_id),
            anchor,
            cursor,
            trigger_character,
        };
        self.current = Some(request.clone());
        self.query_at_request = query.clone();
        self.query = query;
        // Keep showing the previous list until the answer lands, so a re-query does not flicker.
        request
    }

    /// Stores the answer to `id`, or ignores it when a newer request superseded it. Returns
    /// whether anything changed.
    pub fn receive(
        &mut self,
        id: RequestId,
        items: Vec<CompletionItem>,
        is_incomplete: bool,
    ) -> bool {
        if self.current.as_ref().map(|request| request.id) != Some(id) {
            return false;
        }
        let previous = self.selected_item().map(|item| item.label.clone());
        self.candidates = candidates_for(&items);
        self.items = items;
        self.items_request = Some(id);
        self.resolved.clear();
        self.is_incomplete = is_incomplete;
        self.loaded = true;
        self.refilter();
        if let Some(row) = previous.and_then(|label| {
            self.visible
                .iter()
                .position(|&index| self.items[index].label == label)
        }) {
            self.selected = row;
        }
        true
    }

    /// The typed prefix changed. Returns whether the server must be asked again: when its last
    /// answer was incomplete, or when the prefix no longer extends the one it was asked for.
    pub fn update_query(&mut self, query: String) -> bool {
        let needs_requery =
            self.loaded && (self.is_incomplete || !query.starts_with(&self.query_at_request));
        self.query = query;
        if self.loaded {
            self.refilter();
        }
        needs_requery
    }

    fn refilter(&mut self) {
        (self.visible, self.positions) =
            rank_candidates(&self.items, &self.candidates, &self.query)
                .into_iter()
                .unzip();
        self.selected = 0;
    }

    /// The label chars matched by the query in visible `row`; empty when the item filters on a
    /// text other than its label.
    pub fn label_match_positions(&self, row: usize) -> &[usize] {
        let Some(&index) = self.visible.get(row) else {
            return &[];
        };
        let item = &self.items[index];
        if item
            .filter_text
            .as_deref()
            .is_some_and(|text| text != item.label)
        {
            return &[];
        }
        self.positions.get(row).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn close(&mut self) {
        *self = Self {
            next_id: self.next_id,
            triggers: std::mem::take(&mut self.triggers),
            ..Self::default()
        };
    }

    pub fn select_next(&mut self) {
        if !self.visible.is_empty() {
            self.selected = (self.selected + 1) % self.visible.len();
        }
    }

    pub fn select_prev(&mut self) {
        if !self.visible.is_empty() {
            self.selected = (self.selected + self.visible.len() - 1) % self.visible.len();
        }
    }

    pub fn select(&mut self, row: usize) {
        if row < self.visible.len() {
            self.selected = row;
        }
    }

    pub fn selected_item(&self) -> Option<&CompletionItem> {
        self.visible
            .get(self.selected)
            .map(|&index| &self.items[index])
    }

    /// The selected item when it still needs `completionItem/resolve`: it has no documentation
    /// and has not been resolved yet.
    pub fn resolve_target(&self) -> Option<(ResolveKey, &CompletionItem)> {
        let request = self.items_request?;
        let index = *self.visible.get(self.selected)?;
        let item = &self.items[index];
        (item.documentation.is_none() && !self.resolved.contains(&index))
            .then_some((ResolveKey { request, index }, item))
    }

    /// Merges a resolve answer into the item it was asked for; `None` records a failed resolve so
    /// it is not retried. Returns whether the item changed.
    pub fn merge_resolved(&mut self, key: ResolveKey, resolved: Option<CompletionItem>) -> bool {
        if self.items_request != Some(key.request) || key.index >= self.items.len() {
            return false;
        }
        self.resolved.insert(key.index);
        let Some(resolved) = resolved else {
            return false;
        };
        merge_resolved_item(&mut self.items[key.index], resolved);
        true
    }

    pub fn match_count(&self) -> usize {
        self.visible.len()
    }

    /// The window of rows to draw: `(row index, item, is selected)`, at most [`VISIBLE_ROWS`],
    /// scrolled so the selection stays in view.
    pub fn visible_rows(&self) -> impl Iterator<Item = (usize, &CompletionItem, bool)> {
        let start = self
            .selected
            .saturating_sub(VISIBLE_ROWS - 1)
            .min(self.visible.len().saturating_sub(VISIBLE_ROWS));
        self.visible
            .iter()
            .enumerate()
            .skip(start)
            .take(VISIBLE_ROWS)
            .map(move |(row, &index)| (row, &self.items[index], row == self.selected))
    }
}

/// Copies the fields a server fills lazily from `resolved` into `item`, keeping what the item
/// already had when the server left a field out.
pub fn merge_resolved_item(item: &mut CompletionItem, resolved: CompletionItem) {
    if resolved.documentation.is_some() {
        item.documentation = resolved.documentation;
    }
    if resolved.detail.is_some() {
        item.detail = resolved.detail;
    }
    if resolved.additional_text_edits.is_some() {
        item.additional_text_edits = resolved.additional_text_edits;
    }
}

/// Which syntax colour a completion kind's icon is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourRole {
    Function,
    Type,
    Keyword,
    Property,
    Constant,
    Muted,
}

/// The glyph and colour drawn at the start of a completion row.
pub fn icon_for_kind(kind: Option<CompletionItemKind>) -> (Icon, ColourRole) {
    let Some(kind) = kind else {
        return (Icon::Circle, ColourRole::Muted);
    };
    match kind {
        CompletionItemKind::FUNCTION
        | CompletionItemKind::METHOD
        | CompletionItemKind::CONSTRUCTOR => (Icon::Code2, ColourRole::Function),
        CompletionItemKind::EVENT => (Icon::Lightning, ColourRole::Function),
        CompletionItemKind::CLASS | CompletionItemKind::STRUCT => {
            (Icon::LayersThree01, ColourRole::Type)
        }
        CompletionItemKind::INTERFACE => (Icon::LayoutAlt01, ColourRole::Type),
        CompletionItemKind::ENUM => (Icon::ListOpen, ColourRole::Type),
        CompletionItemKind::TYPE_PARAMETER => (Icon::Grid, ColourRole::Type),
        CompletionItemKind::MODULE => (Icon::Import, ColourRole::Type),
        CompletionItemKind::KEYWORD => (Icon::Code1, ColourRole::Keyword),
        CompletionItemKind::OPERATOR => (Icon::Plus, ColourRole::Keyword),
        CompletionItemKind::FIELD | CompletionItemKind::PROPERTY => {
            (Icon::Key, ColourRole::Property)
        }
        CompletionItemKind::VARIABLE => (Icon::CornersOfBox, ColourRole::Property),
        CompletionItemKind::CONSTANT => (Icon::Lock, ColourRole::Constant),
        CompletionItemKind::ENUM_MEMBER => (Icon::BulletedListBlock, ColourRole::Constant),
        CompletionItemKind::VALUE | CompletionItemKind::UNIT => (Icon::Hash, ColourRole::Constant),
        CompletionItemKind::COLOR => (Icon::PaintBrush, ColourRole::Constant),
        CompletionItemKind::SNIPPET => (Icon::TextBlock, ColourRole::Muted),
        CompletionItemKind::FILE => (Icon::File, ColourRole::Muted),
        CompletionItemKind::FOLDER => (Icon::Folder, ColourRole::Muted),
        CompletionItemKind::REFERENCE => (Icon::Link, ColourRole::Muted),
        CompletionItemKind::TEXT => (Icon::TextInput, ColourRole::Muted),
        _ => (Icon::Circle, ColourRole::Muted),
    }
}

/// Indices of the items matching `query`, best first by fuzzy score; equal scores fall back to
/// the server's `sortText` and then the label. An empty query keeps every item, sorted by
/// `sortText`.
#[cfg(test)]
pub fn rank(items: &[CompletionItem], query: &str) -> Vec<usize> {
    rank_candidates(items, &candidates_for(items), query)
        .into_iter()
        .map(|(index, _)| index)
        .collect()
}

fn candidates_for(items: &[CompletionItem]) -> Vec<Candidate> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            Candidate::new(index, item.filter_text.as_deref().unwrap_or(&item.label))
        })
        .collect()
}

fn rank_candidates(
    items: &[CompletionItem],
    candidates: &[Candidate],
    query: &str,
) -> Vec<(usize, Vec<usize>)> {
    let mut matches = match_candidates(query, candidates, &AtomicBool::new(false));
    let sort_key = |index: usize| {
        let item = &items[index];
        (
            item.sort_text.as_deref().unwrap_or(&item.label),
            &item.label,
        )
    };
    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| sort_key(a.id).cmp(&sort_key(b.id)))
            .then_with(|| a.id.cmp(&b.id))
    });
    matches
        .into_iter()
        .map(|found| (found.id, found.positions))
        .collect()
}

/// The text accepting `item` inserts: its edit text, else `insertText`, else the label, with
/// snippet placeholders reduced to their defaults.
pub fn insertion_text(item: &CompletionItem) -> String {
    let raw = match &item.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => edit.new_text.as_str(),
        Some(CompletionTextEdit::InsertAndReplace(edit)) => edit.new_text.as_str(),
        None => item.insert_text.as_deref().unwrap_or(&item.label),
    };
    if item.insert_text_format == Some(InsertTextFormat::SNIPPET) {
        strip_snippet(raw)
    } else {
        raw.to_string()
    }
}

/// The range the server wants replaced, when it gave one. For insert-or-replace edits the
/// replace range is used, which swallows the rest of the word under the cursor.
pub fn edit_range(item: &CompletionItem) -> Option<lsp_types::Range> {
    match &item.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => Some(edit.range),
        Some(CompletionTextEdit::InsertAndReplace(edit)) => Some(edit.replace),
        None => None,
    }
}

/// Reduces LSP snippet syntax to plain text: `$1` and `${1}` vanish, `${1:name}` becomes `name`,
/// `${1|a,b|}` becomes `a`, and `\$` becomes `$`.
pub fn strip_snippet(snippet: &str) -> String {
    let mut out = String::with_capacity(snippet.len());
    let mut chars = snippet.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '$' => match chars.peek() {
                Some('{') => {
                    chars.next();
                    let mut body = String::new();
                    let mut depth = 1;
                    for inner in chars.by_ref() {
                        match inner {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        body.push(inner);
                    }
                    out.push_str(&placeholder_text(&body));
                }
                Some(digit) if digit.is_ascii_digit() => {
                    while chars.peek().is_some_and(char::is_ascii_digit) {
                        chars.next();
                    }
                }
                _ => out.push('$'),
            },
            _ => out.push(ch),
        }
    }
    out
}

/// The default shown for a `${...}` placeholder body such as `1:name`, `1|a,b|` or `1`.
fn placeholder_text(body: &str) -> String {
    let Some(rest) = body.strip_prefix(|c: char| c.is_ascii_digit()) else {
        return String::new();
    };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if let Some(default) = rest.strip_prefix(':') {
        strip_snippet(default)
    } else if let Some(choices) = rest.strip_prefix('|') {
        choices.split([',', '|']).next().unwrap_or("").to_string()
    } else {
        String::new()
    }
}

/// Where the cursor lands after `primary` text is inserted at `primary_start`, given the other
/// edits applied in the same batch: edits that end before the insertion shift it.
pub fn cursor_after_insertion(
    primary_start: CharOffset,
    primary_text: &str,
    other_edits: &[(String, std::ops::Range<CharOffset>)],
) -> CharOffset {
    let mut cursor = primary_start.as_usize() as i64 + primary_text.chars().count() as i64;
    for (text, range) in other_edits {
        if range.end <= primary_start {
            cursor += text.chars().count() as i64
                - (range.end.as_usize() - range.start.as_usize()) as i64;
        }
    }
    CharOffset::from(cursor.max(0) as usize)
}

impl PartialOrd for RequestId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RequestId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

#[cfg(test)]
#[path = "completion_tests.rs"]
mod tests;
