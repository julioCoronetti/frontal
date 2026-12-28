use frontal::core::protocol::{
    fnv1a_64, media_source_label, media_uri_to_path, percent_decode_utf8, MediaItem,
    OpenCodeStreamParser, PromptPayload, ProtocolError, StepType, StreamEvent,
};

#[test]
fn protocol_mod_payload_from_percent_decode_media_labels_and_error_display() {
    let media = MediaItem {
        mime_type: "image/png".into(),
        uri: "file:///tmp/a.png".into(),
    };
    let payload = PromptPayload::new("hi", vec![media]).with_chat_text("   ");
    assert_eq!(payload.display_for_chat(), "hi [Image 1]\n\n[file] a.png");

    let owned = String::from("hello");
    assert_eq!(PromptPayload::from(&owned).text, "hello");
    assert_eq!(PromptPayload::from(owned).text, "hello");

    assert_eq!(percent_decode_utf8("%2"), "%2");
    assert_eq!(percent_decode_utf8("%2F%41"), "/A");

    assert_eq!(media_uri_to_path("file://"), "");
    assert_eq!(media_uri_to_path("file://C:/tmp/a.png"), "C:/tmp/a.png");

    assert_eq!(media_source_label("file:///tmp/img_42.png"), "img_42.png");
    assert_eq!(
        media_source_label("file:///tmp/cache/media/photo.png"),
        "photo.png"
    );
    assert_eq!(
        media_source_label("file:///tmp/frontal_isolated_media/img_1.png"),
        "clipboard"
    );

    assert_eq!(
        ProtocolError::EmptyPrompt.to_string(),
        "Prompt content cannot be empty"
    );
    assert_eq!(
        ProtocolError::UnsupportedMedia("gif".into()).to_string(),
        "Unsupported media: gif"
    );
    assert_eq!(
        ProtocolError::Serialization("bad".into()).to_string(),
        "Serialization error: bad"
    );
    assert_eq!(
        ProtocolError::Deserialization("eof".into()).to_string(),
        "Deserialization error: eof"
    );
}

#[test]
fn opencode_parser_matches_fnv1a_and_step_types() {
    assert!(OpenCodeStreamParser::matches(r#"{"sessionID":"ses_1"}"#));
    assert!(OpenCodeStreamParser::matches(r#"{"part":{}}"#));
    assert!(!OpenCodeStreamParser::matches(r#"{"other":1}"#));

    assert_eq!(fnv1a_64("a"), 0xaf63_dc4c_8601_ec8c);

    let thought = OpenCodeStreamParser::parse_line(r#"{"type":"reasoning","part":{"text":"hmm"}}"#)
        .unwrap()
        .expect("reasoning event");
    let StreamEvent::StepUpdate(su) = thought else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su.step_update.unwrap().step_type, Some(StepType::Thought));

    let finish = OpenCodeStreamParser::parse_line(
        r#"{"type":"step_finish","part":{"tokens":{"input":10,"output":5}}}"#,
    )
    .unwrap()
    .expect("step_finish event");
    let StreamEvent::StepUpdate(su_fin) = finish else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_fin.step_update.unwrap().step_type,
        Some(StepType::AgentResponse)
    );
}
