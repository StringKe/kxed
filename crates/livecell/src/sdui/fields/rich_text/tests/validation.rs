//! 富文本取值的校验与脱水：空白即无值，规则外的文档、链接目标与图片 token 各报字段错误。

use super::*;

const INVALID: &str = "not in a valid format";

fn errors(field: &RichText, value: Value) -> Vec<String> {
    Validator::new()
        .field(field)
        .run_as(
            &json!({ "body": value }),
            &Viewer::authenticated("alice"),
            RenderOperation::Event,
        )
        .remove("body")
        .unwrap_or_default()
}

#[track_caller]
fn assert_accepted(field: &RichText, value: Value) {
    assert_eq!(errors(field, value), Vec::<String>::new());
}

#[track_caller]
fn assert_rejected(field: &RichText, value: Value, reason: &str) {
    let errors = errors(field, value);
    assert!(
        errors.len() == 1 && errors[0].contains(reason),
        "expected `{reason}`, got {errors:?}"
    );
}

#[test]
fn blank_documents_count_as_no_value() {
    let blank = doc(json!([{"type": "paragraph"}, {"type": "paragraph"}]));
    let optional = RichText::make("body");
    let required = RichText::make("body").required();
    let ctx = ClosureCtx::empty();
    let submitted = |value: &Value| optional.as_field().dehydrated(Some(value), &ctx);
    for value in [Value::Null, blank, json!(" "), json!({}), json!([])] {
        assert_eq!(submitted(&value), Some(Value::Null), "{value}");
        assert_accepted(&optional, value.clone());
        assert_rejected(&required, value, "required");
    }
    assert_eq!(submitted(&text("kept")), Some(text("kept")));
}

#[test]
fn a_document_of_unknown_nodes_without_text_is_not_blank() {
    let field = RichText::make("body");
    let ctx = ClosureCtx::empty();
    let video = json!({"type": "youtube", "attrs": {"src": "https://e.test/v"}});
    for node in [json!({"type": "horizontalRule"}), video, json!({})] {
        // 归成空值的话，用户不碰这个字段直接保存，存量内容就被清成 null。
        let stored = doc(json!([node]));
        assert_rejected(&field, stored.clone(), INVALID);
        let submitted = field.as_field().dehydrated(Some(&stored), &ctx);
        assert_eq!(submitted, Some(stored.clone()));
        let html = render(RichText::make("body"), json!({ "body": stored.clone() }));
        assert_eq!(json_attribute(&html, "value"), stored);
    }
}

#[test]
fn documents_outside_the_declared_tools_are_rejected() {
    let field = RichText::make("body").toolbar(&[RichTextTool::Link, RichTextTool::Quote]);
    assert_accepted(&field, text("fine"));
    assert_rejected(&field, json!("<p>html</p>"), INVALID);
    let mut heading = json!({"type": "heading", "attrs": {"level": 2}});
    heading["content"] = json!([{"type": "text", "text": "x"}]);
    assert_rejected(&field, doc(json!([heading])), INVALID);

    let long = text(&"x".repeat(RichTextRules::MAX_BYTES));
    assert_rejected(&field, long, "too long");
    let mut deep = json!({"type": "paragraph", "content": [{"type": "text", "text": "x"}]});
    for _ in 0..RichTextRules::MAX_DEPTH {
        deep = json!({"type": "blockquote", "content": [deep]});
    }
    assert_rejected(&field, doc(json!([deep])), "nested too deeply");

    let from_schema = Validator::from_schema(Schema::new().component(field));
    assert!(from_schema.is_valid(&json!({ "body": text("fine") })));
    assert!(!from_schema.is_valid(&json!({"body": "<p>html</p>"})));
}

#[test]
fn stored_content_that_is_not_submitted_never_blocks_the_form() {
    let field = || RichText::make("body").toolbar(&[RichTextTool::Link]);
    let paragraph = json!({"type": "paragraph", "content": [{"type": "text", "text": "x"}]});
    let quoted = doc(json!([{"type": "blockquote", "content": [paragraph]}]));
    assert_accepted(&field().disabled(), quoted.clone());
    assert_accepted(&field().readonly(), quoted.clone());
    assert_rejected(&field(), quoted.clone(), INVALID);
    assert_rejected(&field().readonly().saved(true), quoted, INVALID);
}

#[test]
fn links_need_an_allowed_protocol_or_a_declared_target() {
    let plain = RichText::make("body");
    assert_accepted(&plain, linked(json!({"href": "https://a.test"})));
    assert_rejected(&plain, linked(json!({"href": "javascript:x"})), INVALID);
    assert_rejected(&plain, linked(json!({"target": "game:1"})), INVALID);

    let targets = RichText::make("body").link_targets("Pages", pages());
    assert_accepted(&targets, linked(json!({"target": "game:1"})));
    assert_rejected(&targets, linked(json!({"target": "game:2"})), INVALID);
}

#[test]
fn image_tokens_pass_the_same_checks_as_uploaded_files() {
    let unavailable = "no longer available";
    assert_rejected(&pictured(), picture("a.png"), unavailable);
    assert_accepted(&pictured().image_unverified_tokens(), picture("a.png"));

    let key = crate::UploadTokenKey::from_secret(&[7; 32]).unwrap();
    let sign = |size, content_type| {
        let viewer = Viewer::authenticated("alice");
        picture(&key.sign_file("a.png", size, content_type, &viewer))
    };
    let verifier = key.clone();
    let verified = pictured()
        .image_accept(&["image/png"])
        .image_max_size_bytes(100usize)
        .image_verify_token(move |token, viewer| verifier.open(token, viewer).is_some());
    assert_accepted(&verified, sign(100, "image/png"));
    assert_rejected(&verified, picture("a.png"), unavailable);
    assert_rejected(&verified, sign(101, "image/png"), "larger than allowed");
    assert_rejected(&verified, sign(1, "image/gif"), "not supported");

    let by_extension = verified.image_accept(&[".png"]);
    assert_accepted(&by_extension, sign(1, "image/png"));
    let gif = key.sign_file("a.gif", 1, "image/gif", &Viewer::authenticated("alice"));
    assert_rejected(&by_extension, picture(&gif), "not supported");
}
