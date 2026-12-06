use super::{FormData, SECRET_EXISTING_SENTINEL, SECRET_MASK_PLACEHOLDER};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::{Language, Locale};
use serde_json::json;

fn lang(tag: &str) -> Language {
    Language::new(Locale::parse(tag).unwrap(), None)
}

#[test]
fn required_str_trims_and_rejects_blank_or_wrong_type() {
    let payload = json!({
        "name": "  Alice  ",
        "blank": "   ",
        "null_field": null,
        "num": 42
    });
    let form = FormData::new(&payload);

    assert_eq!(form.required_str("name").unwrap(), "Alice");

    let missing = form.required_str("missing").unwrap_err();
    assert_eq!(missing.kind(), ResourceErrorKind::Invalid);
    assert_eq!(missing.field(), Some("missing"));
    assert_eq!(missing.localized_message(&lang("zh-CN")), "此字段为必填项");
    assert_eq!(
        missing.localized_message(&lang("en")),
        "This field is required"
    );
    assert_eq!(missing.localized_message(&lang("hi")), "यह फ़ील्ड आवश्यक है");

    assert_eq!(
        form.required_str("blank").unwrap_err().field(),
        Some("blank")
    );
    assert_eq!(
        form.required_str("null_field").unwrap_err().field(),
        Some("null_field")
    );
    assert_eq!(form.required_str("num").unwrap_err().field(), Some("num"));
}

#[test]
fn opt_trimmed_normalizes_blank_and_null_to_none() {
    let payload = json!({
        "note": "  hello world  ",
        "empty": "",
        "spaces": " \t\n ",
        "null_field": null,
        "nested": { "title": "  Nested  " }
    });
    let form = FormData::new(&payload);

    assert_eq!(form.opt_trimmed("note").as_deref(), Some("hello world"));
    assert_eq!(form.opt_trimmed("empty"), None);
    assert_eq!(form.opt_trimmed("spaces"), None);
    assert_eq!(form.opt_trimmed("null_field"), None);
    assert_eq!(form.opt_trimmed("absent"), None);
    assert_eq!(form.opt_trimmed("nested.title").as_deref(), Some("Nested"));
}

#[test]
fn opt_secret_distinguishes_unchanged_from_new_secret() {
    let payload = json!({
        "unchanged_null": null,
        "unchanged_empty": "",
        "unchanged_spaces": "   ",
        "unchanged_bool": true,
        "unchanged_sentinel": SECRET_EXISTING_SENTINEL,
        "unchanged_mask": SECRET_MASK_PLACEHOLDER,
        "rotated": " sk-live-secret-123 "
    });
    let form = FormData::new(&payload);

    assert_eq!(form.opt_secret("missing"), None);
    assert_eq!(form.opt_secret("unchanged_null"), None);
    assert_eq!(form.opt_secret("unchanged_empty"), None);
    assert_eq!(form.opt_secret("unchanged_spaces"), None);
    assert_eq!(form.opt_secret("unchanged_bool"), None);
    assert_eq!(form.opt_secret("unchanged_sentinel"), None);
    assert_eq!(form.opt_secret("unchanged_mask"), None);
    assert_eq!(
        form.opt_secret("rotated").as_deref(),
        Some(" sk-live-secret-123 ")
    );
}

#[test]
fn integer_extractors_accept_numbers_and_strings_leniently() {
    let payload = json!({
        "int_num": -42,
        "int_str": "  -17 ",
        "uint_num": 8080,
        "uint_str": " 9000 ",
        "blank": "  ",
        "negative": "-5",
        "bad": "abc",
        "float": 3.5
    });
    let form = FormData::new(&payload);

    assert_eq!(form.i64_lenient("int_num").unwrap(), -42);
    assert_eq!(form.i64_lenient("int_str").unwrap(), -17);
    assert_eq!(form.opt_i64_lenient("blank").unwrap(), None);
    assert_eq!(form.opt_i64_lenient("missing").unwrap(), None);
    assert_eq!(form.u64_lenient("uint_num").unwrap(), 8080);
    assert_eq!(form.u64_lenient("uint_str").unwrap(), 9000);
    assert_eq!(form.opt_u64_lenient("blank").unwrap(), None);

    let blank_err = form.i64_lenient("blank").unwrap_err();
    assert_eq!(blank_err.field(), Some("blank"));
    assert_eq!(blank_err.kind(), ResourceErrorKind::Invalid);

    let bad_err = form.opt_i64_lenient("bad").unwrap_err();
    assert_eq!(bad_err.field(), Some("bad"));
    assert_eq!(
        bad_err.localized_message(&lang("zh-CN")),
        "请输入有效的整数"
    );

    let neg_err = form.u64_lenient("negative").unwrap_err();
    assert_eq!(neg_err.field(), Some("negative"));
    assert_eq!(
        neg_err.localized_message(&lang("zh-CN")),
        "请输入有效的非负整数"
    );

    assert!(form.i64_lenient("float").is_err());
    assert!(form.u64_lenient("float").is_err());
}

#[test]
fn bool_extractors_support_json_bools_and_form_strings() {
    let payload = json!({
        "b_true": true,
        "b_false": false,
        "s_true": " True ",
        "s_false": "FALSE",
        "s_one": "1",
        "s_zero": "0",
        "s_on": "on",
        "s_off": "off",
        "s_yes": "Yes",
        "s_no": "no",
        "n_one": 1,
        "n_zero": 0,
        "blank": "",
        "bad": "maybe"
    });
    let form = FormData::new(&payload);

    assert_eq!(form.opt_bool("b_true").unwrap(), Some(true));
    assert_eq!(form.opt_bool("b_false").unwrap(), Some(false));
    assert_eq!(form.opt_bool("s_true").unwrap(), Some(true));
    assert_eq!(form.opt_bool("s_false").unwrap(), Some(false));
    assert_eq!(form.opt_bool("s_one").unwrap(), Some(true));
    assert_eq!(form.opt_bool("s_zero").unwrap(), Some(false));
    assert_eq!(form.opt_bool("s_on").unwrap(), Some(true));
    assert_eq!(form.opt_bool("s_off").unwrap(), Some(false));
    assert_eq!(form.opt_bool("s_yes").unwrap(), Some(true));
    assert_eq!(form.opt_bool("s_no").unwrap(), Some(false));
    assert_eq!(form.opt_bool("n_one").unwrap(), Some(true));
    assert_eq!(form.opt_bool("n_zero").unwrap(), Some(false));
    assert_eq!(form.opt_bool("blank").unwrap(), None);
    assert_eq!(form.opt_bool("missing").unwrap(), None);

    assert!(form.bool_or("s_on", false).unwrap());
    assert!(!form.bool_or("s_no", true).unwrap());
    assert!(form.bool_or("blank", true).unwrap());
    assert!(!form.bool_or("missing", false).unwrap());
    assert!(form.bool_or("bad", true).is_err());

    let bad = form.opt_bool("bad").unwrap_err();
    assert_eq!(bad.field(), Some("bad"));
    assert_eq!(bad.localized_message(&lang("zh-CN")), "请输入有效的布尔值");
}

#[test]
fn string_list_accepts_arrays_and_comma_separated_strings() {
    let payload = json!({
        "arr": [" rust ", "", "kxed", "  ", 42],
        "csv": " alpha, beta , , gamma ",
        "empty": " , ",
        "null_field": null
    });
    let form = FormData::new(&payload);

    assert_eq!(form.string_list("arr"), vec!["rust", "kxed", "42"]);
    assert_eq!(form.string_list("csv"), vec!["alpha", "beta", "gamma"]);
    assert!(form.string_list("empty").is_empty());
    assert!(form.string_list("null_field").is_empty());
    assert!(form.string_list("missing").is_empty());
}

#[test]
fn from_map_and_resource_error_validation_work_together() {
    let map = json!({"slug": "ok"}).as_object().unwrap().clone();
    let form = FormData::from_map(&map);
    assert_eq!(form.required_str("slug").unwrap(), "ok");

    let err = ResourceError::validation("slug", "already exists");
    assert_eq!(err.kind(), ResourceErrorKind::Invalid);
    assert_eq!(err.field(), Some("slug"));
    assert_eq!(err.message(), "already exists");
}
