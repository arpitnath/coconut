use lsp_types::{
    Documentation, MarkupContent, MarkupKind, ParameterInformation, ParameterLabel, SignatureHelp,
    SignatureInformation,
};
use string_offset::CharOffset;

use super::{SignatureHelpState, active_signature};

fn parameter(label: ParameterLabel, documentation: Option<&str>) -> ParameterInformation {
    ParameterInformation {
        label,
        documentation: documentation.map(|text| Documentation::String(text.to_string())),
    }
}

fn signature(label: &str, parameters: Vec<ParameterInformation>) -> SignatureInformation {
    SignatureInformation {
        label: label.to_string(),
        documentation: None,
        parameters: Some(parameters),
        active_parameter: None,
    }
}

#[test]
fn locates_the_active_parameter_by_offsets() {
    let help = SignatureHelp {
        signatures: vec![signature(
            "greet(who: string, loud?: boolean): string",
            vec![
                parameter(ParameterLabel::LabelOffsets([6, 17]), None),
                parameter(ParameterLabel::LabelOffsets([19, 33]), Some("Shout it.")),
            ],
        )],
        active_signature: Some(0),
        active_parameter: Some(1),
    };
    let active = active_signature(&help).unwrap();
    assert_eq!(
        &active.label[active.active_parameter.clone().unwrap()],
        "loud?: boolean"
    );
    assert_eq!(active.parameter_documentation.as_deref(), Some("Shout it."));
    assert_eq!(
        active.position, None,
        "a single signature shows no position"
    );
}

#[test]
fn locates_the_active_parameter_by_name_at_a_token_boundary() {
    let help = SignatureHelp {
        signatures: vec![signature(
            "f(data: number, a: number)",
            vec![
                parameter(ParameterLabel::Simple("data: number".to_string()), None),
                parameter(ParameterLabel::Simple("a: number".to_string()), None),
            ],
        )],
        active_signature: None,
        active_parameter: Some(1),
    };
    let active = active_signature(&help).unwrap();
    assert_eq!(active.active_parameter, Some(16..25));
}

#[test]
fn signature_level_active_parameter_wins_and_position_is_reported() {
    let mut second = signature(
        "f(x)",
        vec![parameter(ParameterLabel::Simple("x".into()), None)],
    );
    second.active_parameter = Some(0);
    let help = SignatureHelp {
        signatures: vec![signature("f()", vec![]), second],
        active_signature: Some(1),
        active_parameter: Some(5),
    };
    let active = active_signature(&help).unwrap();
    assert_eq!(active.label, "f(x)");
    assert_eq!(active.active_parameter, Some(2..3));
    assert_eq!(active.position, Some((2, 2)));
}

#[test]
fn out_of_range_indices_fall_back_safely() {
    let help = SignatureHelp {
        signatures: vec![signature("f()", vec![])],
        active_signature: Some(7),
        active_parameter: Some(3),
    };
    let active = active_signature(&help).unwrap();
    assert_eq!(active.label, "f()");
    assert_eq!(active.active_parameter, None);
    assert!(
        active_signature(&SignatureHelp {
            signatures: vec![],
            active_signature: None,
            active_parameter: None
        })
        .is_none()
    );
}

#[test]
fn offsets_are_utf16_and_markup_docs_are_trimmed() {
    let help = SignatureHelp {
        signatures: vec![SignatureInformation {
            label: "f(😀: string, b: number)".to_string(),
            documentation: None,
            parameters: Some(vec![
                parameter(ParameterLabel::LabelOffsets([2, 12]), None),
                parameter(ParameterLabel::LabelOffsets([14, 23]), None),
            ]),
            active_parameter: None,
        }],
        active_signature: Some(0),
        active_parameter: Some(1),
    };
    let mut with_markup = help.clone();
    with_markup.signatures[0].parameters.as_mut().unwrap()[1].documentation =
        Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: "  The count.\n".to_string(),
        }));
    let active = active_signature(&with_markup).unwrap();
    let range = active.active_parameter.clone().unwrap();
    assert_eq!(
        active
            .label
            .chars()
            .skip(range.start)
            .take(range.len())
            .collect::<String>(),
        "b: number"
    );
    assert_eq!(
        active.parameter_documentation.as_deref(),
        Some("The count.")
    );
}

#[test]
fn state_ignores_stale_answers_and_closes_on_none() {
    let mut state = SignatureHelpState::default();
    let first = state.begin_request(CharOffset::from(3), Some("(".into()));
    let second = state.begin_request(CharOffset::from(4), None);
    let help = SignatureHelp {
        signatures: vec![signature("f()", vec![])],
        active_signature: None,
        active_parameter: None,
    };
    assert!(!state.receive(first.id, Some(help.clone())));
    assert!(state.shown().is_none());
    assert!(state.receive(second.id, Some(help)));
    assert_eq!(state.shown().unwrap().1, CharOffset::from(4));

    let third = state.begin_request(CharOffset::from(5), None);
    assert!(state.receive(third.id, None));
    assert!(state.shown().is_none());
    assert!(!state.is_active());
}

#[test]
fn trigger_characters_are_matched_exactly() {
    let mut state = SignatureHelpState::default();
    state.set_triggers(vec!["(".into(), ",".into()]);
    assert!(state.is_trigger_char('('));
    assert!(state.is_trigger_char(','));
    assert!(!state.is_trigger_char(')'));
}
