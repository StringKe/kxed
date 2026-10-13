use crate::support::Fixture;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use kxed_core::{FieldViolation, ValidationMessages, CUSTOM_RULE};
use kxed_plugin_i18n::{I18n, I18nPlugin};

const EN: &str = "greeting = Hello
validation-length-min = { $min ->
    [one] { $field } must be at least { $min } character
   *[other] { $field } must be at least { $min } characters
}
validation-coupon-reserved = { $field } is reserved
";

const ZH: &str = "greeting = 你好
validation-length-min = { $field } 至少 { $min } 个字符
";

fn length_min(min: &str) -> FieldViolation {
    let english = format!("length is lower than {min}");
    FieldViolation::new(
        "username",
        "length_min",
        vec![("min", min.to_owned())],
        english,
    )
}

fn headers(pairs: &[(HeaderName, &'static str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.insert(name.clone(), HeaderValue::from_static(value));
    }
    headers
}

/// 选入 i18n 后 `Valid<..>` 的字段文案按请求协商的语言查 `validation-<rule>`，规则参数按 Fluent 参数插值。
#[tokio::test]
async fn validation_messages_follow_the_negotiated_locale_and_keep_english_without_a_key() {
    let fixture = Fixture::new(&[("en", EN), ("zh-CN", ZH)]);
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let messages = running.require_state::<ValidationMessages>().unwrap();
    let accept = ACCEPT_LANGUAGE;

    let mut violations = vec![
        length_min("3"),
        FieldViolation::new("coupon", CUSTOM_RULE, Vec::new(), "coupon-reserved"),
        FieldViolation::new("coupon", CUSTOM_RULE, Vec::new(), "Coupon is reserved."),
        FieldViolation::new(
            "contact",
            "email",
            vec![("reason", "missing_at".into())],
            "bad",
        ),
    ];
    messages.rewrite(&headers(&[(accept.clone(), "zh-CN")]), &mut violations);
    let texts: Vec<_> = violations.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        [
            "username 至少 3 个字符",
            "coupon is reserved",
            "Coupon is reserved.",
            "contact 不是有效的邮箱地址"
        ],
        "a key only the default locale has falls back to it; a built-in rule the app leaves out uses the built-in catalog; an English sentence stays"
    );

    let mut plural = vec![length_min("1"), length_min("8")];
    let english = headers(&[(accept, "zh-CN"), (COOKIE, "kxed_locale=en")]);
    messages.rewrite(&english, &mut plural);
    assert_eq!(plural[0].message(), "username must be at least 1 character");
    assert_eq!(
        plural[1].message(),
        "username must be at least 8 characters"
    );

    let i18n = running.require_state::<I18n>().unwrap();
    assert!(
        i18n.catalog().missing_total().is_empty(),
        "validation keys are optional and never count as missing"
    );
    running.shutdown().await.unwrap();
}

/// 应用目录不写任何 `validation-*` 时用内置的 en 与 zh-CN 文案；应用写了同名 key 时以应用为准，只覆盖英文也不会让中文请求拿到英文。
#[tokio::test]
async fn built_in_messages_cover_rules_the_application_does_not_translate() {
    let fixture = Fixture::new(&[
        (
            "en",
            "greeting = Hello\nvalidation-required = { $field } cannot be blank",
        ),
        (
            "zh-CN",
            "greeting = 你好\nvalidation-length-min = 请至少输入 { $min } 个字符",
        ),
    ]);
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let messages = running.require_state::<ValidationMessages>().unwrap();
    let violations = || {
        vec![
            length_min("3"),
            FieldViolation::new("title", "required", Vec::new(), "not set"),
            FieldViolation::new("coupon", CUSTOM_RULE, Vec::new(), "coupon-unknown"),
        ]
    };

    let mut chinese = violations();
    messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, "zh-CN")]), &mut chinese);
    let texts: Vec<_> = chinese.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        ["请至少输入 3 个字符", "title 不能为空", "coupon-unknown"],
        "the app key wins, the English-only override does not shadow the built-in Chinese, an id without any key stays"
    );

    let mut english = violations();
    messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, "en")]), &mut english);
    let texts: Vec<_> = english.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        [
            "username must be at least 3 characters",
            "title cannot be blank",
            "coupon-unknown"
        ]
    );

    let i18n = running.require_state::<I18n>().unwrap();
    assert!(i18n.catalog().missing_total().is_empty());
    running.shutdown().await.unwrap();
}

/// 没装 `I18nPlugin` 时 AppState 里没有改写器，`Valid<..>` 保持 garde 的英文原文。
#[tokio::test]
async fn without_the_plugin_no_validation_messages_are_installed() {
    let fixture = Fixture::new(&[("en", EN)]);
    let mut running = fixture.harness().boot().await.unwrap();
    assert!(running.state::<ValidationMessages>().is_none());
    running.shutdown().await.unwrap();
}
