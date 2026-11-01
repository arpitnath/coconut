//! Signature help state and the pure shaping of a server's `SignatureHelp` into what the card
//! draws: the active signature's label split around the active parameter, plus that parameter's
//! documentation.
use std::ops::Range;

use lsp_types::{Documentation, ParameterLabel, SignatureHelp};
use string_offset::CharOffset;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelpRequest {
    pub id: RequestId,
    pub cursor: CharOffset,
    /// The character just typed when it is one the server asked to be triggered on.
    pub trigger_character: Option<String>,
}

/// What the card shows for the active signature. `label` is split by `active_parameter`, a char
/// range into it, so the active parameter can be drawn differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSignature {
    pub label: String,
    pub active_parameter: Option<Range<usize>>,
    pub parameter_documentation: Option<String>,
    /// "2 of 3" style position when the server offered several signatures.
    pub position: Option<(usize, usize)>,
}

#[derive(Debug, Default)]
pub struct SignatureHelpState {
    next_id: u64,
    /// The request in flight, with the cursor it was sent for.
    current: Option<(RequestId, CharOffset)>,
    shown: Option<(ActiveSignature, CharOffset)>,
    triggers: Vec<String>,
}

impl SignatureHelpState {
    pub fn set_triggers(&mut self, triggers: Vec<String>) {
        self.triggers = triggers;
    }

    pub fn is_trigger_char(&self, ch: char) -> bool {
        let mut buffer = [0; 4];
        let as_str: &str = ch.encode_utf8(&mut buffer);
        self.triggers.iter().any(|trigger| trigger == as_str)
    }

    /// A request is in flight or a card is showing.
    pub fn is_active(&self) -> bool {
        self.current.is_some() || self.shown.is_some()
    }

    /// The signature to draw and the cursor position it was fetched for (the card's anchor).
    pub fn shown(&self) -> Option<(&ActiveSignature, CharOffset)> {
        self.shown
            .as_ref()
            .map(|(signature, anchor)| (signature, *anchor))
    }

    pub fn begin_request(
        &mut self,
        cursor: CharOffset,
        trigger_character: Option<String>,
    ) -> SignatureHelpRequest {
        self.next_id += 1;
        let id = RequestId(self.next_id);
        self.current = Some((id, cursor));
        SignatureHelpRequest {
            id,
            cursor,
            trigger_character,
        }
    }

    /// Stores the answer to `id`, or ignores a superseded one. `None` from the server means the
    /// cursor is not inside a call, which closes the card. Returns whether anything changed.
    pub fn receive(&mut self, id: RequestId, help: Option<SignatureHelp>) -> bool {
        let Some((current_id, cursor)) = self.current else {
            return false;
        };
        if current_id != id {
            return false;
        }
        self.current = None;
        self.shown = help
            .as_ref()
            .and_then(active_signature)
            .map(|signature| (signature, cursor));
        true
    }

    pub fn close(&mut self) {
        self.current = None;
        self.shown = None;
    }
}

/// The signature the server marks active, with its active parameter located in the label.
pub fn active_signature(help: &SignatureHelp) -> Option<ActiveSignature> {
    let count = help.signatures.len();
    let index = help
        .active_signature
        .map(|index| index as usize)
        .filter(|&index| index < count)
        .unwrap_or(0);
    let signature = help.signatures.get(index)?;

    let parameters = signature.parameters.as_deref().unwrap_or(&[]);
    let active_index = signature
        .active_parameter
        .or(help.active_parameter)
        .map(|index| index as usize);
    let parameter = active_index.and_then(|index| parameters.get(index));

    let active_parameter = parameter.and_then(|parameter| match &parameter.label {
        ParameterLabel::LabelOffsets([start, end]) => {
            // Offsets are UTF-16 code units into the label.
            let start = utf16_to_char_index(&signature.label, *start as usize);
            let end = utf16_to_char_index(&signature.label, *end as usize);
            (start < end).then_some(start..end)
        }
        ParameterLabel::Simple(text) => find_parameter(&signature.label, text),
    });

    Some(ActiveSignature {
        label: signature.label.clone(),
        active_parameter,
        parameter_documentation: parameter
            .and_then(|parameter| parameter.documentation.as_ref())
            .map(documentation_text)
            .filter(|text| !text.is_empty()),
        position: (count > 1).then_some((index + 1, count)),
    })
}

/// Where a parameter named by text sits in the label, as a char range. Matched only at a token
/// boundary so `a` does not match inside `data`.
fn find_parameter(label: &str, parameter: &str) -> Option<Range<usize>> {
    if parameter.is_empty() {
        return None;
    }
    let chars: Vec<char> = label.chars().collect();
    let needle: Vec<char> = parameter.chars().collect();
    let is_boundary = |ch: Option<&char>| ch.is_none_or(|c| !(c.is_alphanumeric() || *c == '_'));
    (0..=chars.len().saturating_sub(needle.len()))
        .find(|&start| {
            chars[start..start + needle.len()] == needle[..]
                && is_boundary(start.checked_sub(1).and_then(|i| chars.get(i)))
                && is_boundary(chars.get(start + needle.len()))
        })
        .map(|start| start..start + needle.len())
}

fn utf16_to_char_index(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.chars().enumerate() {
        if units >= utf16_offset {
            return index;
        }
        units += ch.len_utf16();
    }
    text.chars().count()
}

fn documentation_text(documentation: &Documentation) -> String {
    match documentation {
        Documentation::String(text) => text.trim().to_string(),
        Documentation::MarkupContent(content) => content.value.trim().to_string(),
    }
}

#[cfg(test)]
#[path = "signature_help_tests.rs"]
mod tests;
