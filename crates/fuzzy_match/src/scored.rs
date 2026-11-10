//! A scored fuzzy matcher: a local alignment of the query against each candidate that rewards
//! matches at word starts, camelCase humps and path separators, rewards consecutive runs, and
//! charges for gaps. Matching ignores case; matching the query's case earns a small bonus.
use std::sync::atomic::{AtomicBool, Ordering};

const SCORE_MATCH: i32 = 16;
const BONUS_FIRST_CHAR: i32 = 10;
const BONUS_PATH: i32 = 10;
const BONUS_BOUNDARY: i32 = 8;
const BONUS_CAMEL: i32 = 7;
const BONUS_CONSECUTIVE: i32 = 6;
const BONUS_CASE: i32 = 1;
const PENALTY_GAP_START: i32 = 3;
const PENALTY_GAP_EXTEND: i32 = 1;
const IMPOSSIBLE: i32 = i32::MIN / 4;
const MAX_CHARS: usize = 4096;

/// Lists longer than this are scored across threads by [`match_candidates`]; callers should
/// also move such lists off the main thread.
pub const PARALLEL_THRESHOLD: usize = 500;

/// A string prepared for matching. Building the list once and keeping it caches the lowercased
/// characters across queries.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// Caller-defined identifier carried into [`Match::id`].
    pub id: usize,
    chars: Vec<char>,
    lower: Vec<char>,
}

impl Candidate {
    pub fn new(id: usize, text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let lower = chars.iter().map(|&c| lower_char(c)).collect();
        Self { id, chars, lower }
    }

    pub fn char_count(&self) -> usize {
        self.chars.len()
    }
}

/// A matched candidate: its score (higher is better) and the char indices that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub id: usize,
    pub score: i64,
    pub positions: Vec<usize>,
}

/// A query prepared for matching many candidates.
#[derive(Debug, Clone)]
pub struct Query {
    chars: Vec<char>,
    lower: Vec<char>,
}

impl Query {
    /// Whitespace in the query is ignored.
    pub fn new(query: &str) -> Self {
        let chars: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
        let lower = chars.iter().map(|&c| lower_char(c)).collect();
        Self { chars, lower }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
}

/// Scores `text` against `query`; `None` when the query is not a subsequence of the text.
pub fn score(query: &str, text: &str) -> Option<Match> {
    Scratch::default().score(&Query::new(query), &Candidate::new(0, text))
}

/// Scores every candidate against `query` and returns the matches best first (ties go to the
/// shorter candidate, then to list order). An empty query returns every candidate in order with
/// score 0. Stops early, returning what it has, once `cancel` is set.
pub fn match_candidates(query: &str, candidates: &[Candidate], cancel: &AtomicBool) -> Vec<Match> {
    let query = Query::new(query);
    if query.is_empty() {
        return candidates
            .iter()
            .map(|candidate| Match {
                id: candidate.id,
                score: 0,
                positions: Vec::new(),
            })
            .collect();
    }
    let mut matches = if candidates.len() > PARALLEL_THRESHOLD {
        let threads = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 8);
        let chunk = candidates.len().div_ceil(threads);
        std::thread::scope(|scope| {
            let handles: Vec<_> = candidates
                .chunks(chunk)
                .map(|slice| scope.spawn(|| match_slice(&query, slice, cancel)))
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap_or_default())
                .collect()
        })
    } else {
        match_slice(&query, candidates, cancel)
    };
    let lengths: std::collections::HashMap<usize, usize> = candidates
        .iter()
        .map(|candidate| (candidate.id, candidate.chars.len()))
        .collect();
    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| lengths.get(&a.id).cmp(&lengths.get(&b.id)))
    });
    matches
}

fn match_slice(query: &Query, candidates: &[Candidate], cancel: &AtomicBool) -> Vec<Match> {
    let mut scratch = Scratch::default();
    let mut out = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if index % 256 == 0 && cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(found) = scratch.score(query, candidate) {
            out.push(found);
        }
    }
    out
}

fn lower_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn bonus(chars: &[char], j: usize) -> i32 {
    if j == 0 {
        return BONUS_FIRST_CHAR;
    }
    let prev = chars[j - 1];
    let cur = chars[j];
    match prev {
        '/' | '\\' => BONUS_PATH,
        '_' | '-' | ' ' | '.' | ':' => BONUS_BOUNDARY,
        _ if prev.is_lowercase() && cur.is_uppercase() => BONUS_CAMEL,
        _ if !prev.is_ascii_digit() && cur.is_ascii_digit() => BONUS_CAMEL,
        _ if !prev.is_alphanumeric() && cur.is_alphanumeric() => BONUS_BOUNDARY,
        _ => 0,
    }
}

#[derive(Default)]
struct Scratch {
    scores: Vec<i32>,
    back: Vec<u32>,
    bonuses: Vec<i32>,
}

impl Scratch {
    fn score(&mut self, query: &Query, candidate: &Candidate) -> Option<Match> {
        let m = query.lower.len();
        let n = candidate.lower.len().min(MAX_CHARS);
        if m == 0 || m > n || !is_subsequence(&query.lower, &candidate.lower[..n]) {
            return None;
        }
        self.scores.clear();
        self.scores.resize(m * n, IMPOSSIBLE);
        self.back.clear();
        self.back.resize(m * n, 0);
        self.bonuses.clear();
        self.bonuses
            .extend((0..n).map(|j| bonus(&candidate.chars, j)));

        for i in 0..m {
            let q = query.lower[i];
            let mut best_gap = IMPOSSIBLE;
            let mut best_gap_at = 0usize;
            for j in i..n {
                if i > 0 && j >= 2 {
                    let k = j - 2;
                    let prev = self.scores[(i - 1) * n + k];
                    let reach = prev + PENALTY_GAP_EXTEND * k as i32;
                    if prev > IMPOSSIBLE && reach > best_gap {
                        best_gap = reach;
                        best_gap_at = k;
                    }
                }
                if candidate.lower[j] != q {
                    continue;
                }
                let case = if candidate.chars[j] == query.chars[i] {
                    BONUS_CASE
                } else {
                    0
                };
                let bonus = self.bonuses[j];
                let cell = i * n + j;
                if i == 0 {
                    self.scores[cell] = SCORE_MATCH + case + bonus * 2;
                    continue;
                }
                let consecutive = self.scores[(i - 1) * n + j - 1];
                let from_consecutive = if consecutive > IMPOSSIBLE {
                    consecutive + bonus.max(BONUS_CONSECUTIVE)
                } else {
                    IMPOSSIBLE
                };
                let from_gap = if best_gap > IMPOSSIBLE {
                    best_gap - PENALTY_GAP_EXTEND * (j as i32 - 2) - PENALTY_GAP_START + bonus
                } else {
                    IMPOSSIBLE
                };
                let (best, from) = if from_consecutive >= from_gap {
                    (from_consecutive, j - 1)
                } else {
                    (from_gap, best_gap_at)
                };
                if best > IMPOSSIBLE {
                    self.scores[cell] = best + SCORE_MATCH + case;
                    self.back[cell] = from as u32;
                }
            }
        }

        let last = (m - 1) * n;
        let (end, &best) = self.scores[last..last + n]
            .iter()
            .enumerate()
            .max_by_key(|&(j, score)| (*score, std::cmp::Reverse(j)))?;
        if best <= IMPOSSIBLE {
            return None;
        }
        let mut positions = vec![0; m];
        let mut j = end;
        for i in (0..m).rev() {
            positions[i] = j;
            if i > 0 {
                j = self.back[i * n + j] as usize;
            }
        }
        Some(Match {
            id: candidate.id,
            score: best as i64,
            positions,
        })
    }
}

fn is_subsequence(query: &[char], text: &[char]) -> bool {
    let mut rest = query.iter().peekable();
    for c in text {
        if rest.peek() == Some(&c) {
            rest.next();
        }
    }
    rest.peek().is_none()
}

#[cfg(test)]
#[path = "scored_tests.rs"]
mod tests;
