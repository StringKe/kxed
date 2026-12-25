use crate::support::Fixture;
use kxed_core::http::header::{ACCEPT_LANGUAGE, COOKIE};
use kxed_core::http::{HeaderMap, HeaderName, HeaderValue};
use kxed_core::{CUSTOM_RULE, FieldViolation, ValidationMessages};
use kxed_plugins::i18n::{I18n, I18nPlugin};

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
    FieldViolation::new("username", "length_min", english).with_param("min", min)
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
        FieldViolation::new("coupon", CUSTOM_RULE, "coupon-reserved"),
        FieldViolation::new("coupon", CUSTOM_RULE, "Coupon is reserved."),
        FieldViolation::new("contact", "email", "bad").with_param("reason", "missing_at"),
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
        i18n.catalog().miss_total().is_empty(),
        "validation keys are optional and never count as missing"
    );
    running.shutdown().await.unwrap();
}

/// 应用目录不写任何 `validation-*` 时用内置的 en、hi 与 zh-CN 文案；应用写了同名 key 时以应用为准，只覆盖英文也不会让中文请求拿到英文。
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
            FieldViolation::new("title", "required", "not set"),
            FieldViolation::new("coupon", CUSTOM_RULE, "coupon-unknown"),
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
    assert!(i18n.catalog().miss_total().is_empty());
    running.shutdown().await.unwrap();
}

/// 内置文案里的取值范围与长度上限不按语言分组：端口上限写 65535，年份范围写 1900，非数字边界原样插入。
#[tokio::test]
async fn built_in_range_and_length_bounds_are_not_grouped_in_any_locale() {
    let fixture = Fixture::new(&[("en", "greeting = Hello"), ("zh-CN", "greeting = 你好")]);
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let messages = running.require_state::<ValidationMessages>().unwrap();
    let violations = || {
        vec![
            FieldViolation::new("port", "range_max", "greater than 65535")
                .with_param("max", "65535"),
            FieldViolation::new("year", "range_min", "lower than 1900").with_param("min", "1900"),
            FieldViolation::new("day", "range_min", "lower than 2026-01-01")
                .with_param("min", "2026-01-01"),
            length_min("10000"),
        ]
    };
    for (locale, expected) in [
        (
            "en",
            [
                "port must be at most 65535",
                "year must be at least 1900",
                "day must be at least 2026-01-01",
                "username must be at least 10000 characters",
            ],
        ),
        (
            "zh-CN",
            [
                "port 不能大于 65535",
                "year 不能小于 1900",
                "day 不能小于 2026-01-01",
                "username 至少 10000 个字符",
            ],
        ),
    ] {
        let mut rewritten = violations();
        messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, locale)]), &mut rewritten);
        let texts: Vec<_> = rewritten.iter().map(FieldViolation::message).collect();
        assert_eq!(texts, expected, "{locale}");
    }
    let i18n = running.require_state::<I18n>().unwrap();
    assert!(i18n.catalog().format_error_total().is_empty());
    running.shutdown().await.unwrap();
}

const LABELED_EN: &str = "greeting = Hello
validation-length-min--username = Pick a username of at least { $min } characters
";

const LABELED_ZH: &str = "greeting = 你好
field-username = 用户名
field-contact = 联系邮箱
field-password = 密码
field-password_confirmation = 确认密码
field-items-name = 商品名称
validation-email = { $field } 格式不对
validation-email--contact = 请填写工作邮箱
validation-required--items-name = 每个商品都要填写{ $field }
";

/// `field-<field>` 替换 `$field` 与 `$other`，`validation-<rule>--<field>` 优先于规则级 key，字段路径里的 `.` 换成 `-`、下标去掉。
#[tokio::test]
async fn field_labels_and_field_specific_messages_follow_the_negotiated_locale() {
    let fixture = Fixture::new(&[("en", LABELED_EN), ("zh-CN", LABELED_ZH)]);
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let messages = running.require_state::<ValidationMessages>().unwrap();
    let email =
        |field: &str| FieldViolation::new(field, "email", "bad").with_param("reason", "missing_at");
    let required = |field: &str| FieldViolation::new(field, "required", "not set");
    let violations = || {
        vec![
            length_min("3"),
            email("contact"),
            email("backup_email"),
            FieldViolation::new("password_confirmation", "matches", "does not match")
                .with_param("other", "password"),
            required("items[0].name"),
            required("items[12].name"),
            required("title"),
        ]
    };

    let mut chinese = violations();
    messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, "zh-CN")]), &mut chinese);
    let texts: Vec<_> = chinese.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        [
            "用户名 至少 3 个字符",
            "请填写工作邮箱",
            "backup_email 格式不对",
            "确认密码 必须与 密码 一致",
            "每个商品都要填写商品名称",
            "每个商品都要填写商品名称",
            "title 不能为空",
        ],
        "an English-only field override leaves the built-in Chinese; the field key beats the rule key; labels replace $field and $other; every list element shares one key"
    );
    assert_eq!(
        chinese[3].to_json()["params"]["other"],
        "password",
        "params keep the raw field name"
    );
    assert_eq!(
        chinese[4].field(),
        "items[0].name",
        "the reported path stays raw"
    );

    let mut english = violations();
    messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, "en")]), &mut english);
    let texts: Vec<_> = english.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        [
            "Pick a username of at least 3 characters",
            "contact is not a valid email address",
            "backup_email is not a valid email address",
            "password_confirmation must match password",
            "items[0].name is required",
            "items[12].name is required",
            "title is required",
        ],
        "a locale without labels keeps the raw field path"
    );

    let i18n = running.require_state::<I18n>().unwrap();
    assert!(
        i18n.catalog().miss_total().is_empty(),
        "labels are optional keys and never count as missing"
    );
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

/// 内置印地语文案按它自己的复数类别选分支：1 走 `one`，5 走 `other`。
#[tokio::test]
async fn built_in_hindi_uses_its_own_plural_categories() {
    let fixture = Fixture::new(&[
        ("en", "greeting = Hello"),
        ("hi", "greeting = नमस्ते"),
        ("zh-CN", "greeting = 你好"),
    ]);
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let messages = running.require_state::<ValidationMessages>().unwrap();
    let mut violations = vec![length_min("1"), length_min("5")];
    messages.rewrite(&headers(&[(ACCEPT_LANGUAGE, "hi")]), &mut violations);
    let texts: Vec<_> = violations.iter().map(FieldViolation::message).collect();
    assert_eq!(
        texts,
        [
            "username में कम से कम 1 वर्ण होना चाहिए",
            "username में कम से कम 5 वर्ण होने चाहिए"
        ]
    );
    running.shutdown().await.unwrap();
}
