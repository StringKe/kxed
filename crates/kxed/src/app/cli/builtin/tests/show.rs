use super::super::config::SHOW;
use super::super::redact::{Leaf, is_secret, is_sensitive_name, looks_secret, strip_credentials};
use super::json_of;
use crate::App;
use crate::app::config_check_tests::runtime_with;
use kxed_core::command::{ParsedArgs, USAGE_CODE};
use serde_json::{Value, json};

#[test]
fn credentials_inside_values_are_removed_and_everything_else_is_kept() {
    let cases = [
        (
            "postgres://kxed:sentinel@db:5432/app?ssl=1",
            "postgres://kxed:<redacted>@db:5432/app?ssl=1",
        ),
        (
            "redis://a:one@h1:6379,redis://b:two@h2",
            "redis://a:<redacted>@h1:6379,redis://b:<redacted>@h2",
        ),
        // 密码里未编码的 `/ ? # ,` 不截断 userinfo。
        (
            "postgres://u:pa/ss?w#r,d@host/db",
            "postgres://u:<redacted>@host/db",
        ),
        (
            "http://ch:8123/?user=u&password=sentinel",
            "http://ch:8123/?user=u&password=<redacted>",
        ),
        (
            "postgres://host/db?sslmode=require&api_key=sentinel#frag",
            "postgres://host/db?sslmode=require&api_key=<redacted>#frag",
        ),
        ("user:sentinel@host:5432", "user:<redacted>@host:5432"),
        (
            "host=db user=app password=sentinel dbname=app",
            "host=db user=app password=<redacted> dbname=app",
        ),
        // 没有 `:` 的 userinfo 分不出用户名与 token，scheme 之后的整段遮掉。
        ("postgres://kxed@db/app", "postgres://<redacted>@db/app"),
        (
            "https://ghp_sentinel@git.example.com/org/repo.git",
            "https://<redacted>@git.example.com/org/repo.git",
        ),
        (
            "https://host/invite?email=ops@example.com",
            "https://host/invite?email=ops@example.com",
        ),
        (
            "https://sentry.example.com/1?key=sentinel&dsn=sentinel",
            "https://sentry.example.com/1?key=<redacted>&dsn=<redacted>",
        ),
        // 查询参数里的签名与密钥：作配置键名时 `key` 不算，作 URL 参数时算。
        (
            "https://bucket.example.com/a?sig=sentinel&se=2026",
            "https://bucket.example.com/a?sig=<redacted>&se=2026",
        ),
        (
            "https://api.example.com/v1?Signature=sentinel&token=sentinel",
            "https://api.example.com/v1?Signature=<redacted>&token=<redacted>",
        ),
        ("sqlite::memory:", "sqlite::memory:"),
        ("127.0.0.1:8080", "127.0.0.1:8080"),
        ("ops@example.com", "ops@example.com"),
        ("plain text", "plain text"),
    ];
    for (input, expected) in cases {
        assert_eq!(strip_credentials(input), expected, "{input}");
    }
}

#[test]
fn a_secret_field_hides_its_subtree_but_not_its_namesakes() {
    let secrets = ["storage.url", "headers", "disks.*.s3.secret_access_key"];
    assert!(is_secret("storage.url", &secrets));
    assert!(is_secret("headers.authorization", &secrets));
    assert!(!is_secret("storage.urls", &secrets));
    assert!(!is_secret("storage", &secrets));
    assert!(is_secret("disks.media.s3.secret_access_key", &secrets));
    assert!(!is_secret("disks.media.s3.bucket", &secrets));
    assert!(!is_secret("disks.media", &secrets));
}

/// 没登记的键按名字兜底：嵌套结构体里漏登记的 secret 不显示原值，名字只是沾边的键不受影响。
#[test]
fn unregistered_keys_with_sensitive_names_are_secret() {
    for name in [
        "password",
        "db_password",
        "client_secret",
        "refresh_token",
        "api_key",
        "private_key",
        "credentials",
        "psk",
        "API-KEY",
        "passphrase",
        "key_passphrase",
        "authorization",
        "bearer",
        "sentry_dsn",
        "apikey",
        "access_token",
        "jwt_secret_base64",
        "private_key_pem",
        "private_key_pem_b64",
        "signing_key_hex",
        "client_secret_b64",
        // 复数是一组凭据，同样判定。
        "api_keys",
        "tokens",
        "refresh_tokens",
        "secrets",
        "passwords",
        "psks",
        "private_keys_pem",
        // 编码过的 key 只能是密钥材料。
        "key_base64",
        "token_key_base64",
        "app_key",
        "master_key",
        "hmac_key",
        "session_key",
        "cookie_key",
        "client_key",
        "auth_key",
        "smtp_pass",
        "secret_key_base",
        "secretkey",
        "privkey",
        "accesskey",
    ] {
        assert!(is_sensitive_name(name), "{name}");
    }
    for name in [
        "token_ttl",
        "cache_key",
        "cache_keys",
        "sort_key",
        "partition_key",
        "keys",
        "status",
        "address",
        "key",
        "secret_rotation_days",
        "passwordless",
        "url",
        "hex",
        "color_hex",
        "cert_pem",
        "dsn_timeout",
    ] {
        assert!(!is_sensitive_name(name), "{name}");
    }
    let leaf = |field: &str, value: Value| Leaf {
        key: format!("billing.{field}"),
        field: field.to_owned(),
        value,
    };
    assert!(looks_secret(&leaf("provider.api_key", json!("sentinel"))));
    assert!(looks_secret(&leaf("credentials.user", json!("app"))));
    // 数组元素沿用字段名：`api_keys = ["..."]` 的每个元素都遮住。
    assert!(looks_secret(&leaf("provider.api_keys", json!("sk_live"))));
    assert!(!looks_secret(&leaf(
        "provider.endpoint",
        json!("https://x")
    )));
    // 数字与布尔不是凭据：开关与上限照常显示。
    assert!(!looks_secret(&leaf("password.max_iterations", json!(3))));
    assert!(!looks_secret(&leaf("cors.allow_credentials", json!(true))));
}

/// derive 看不到嵌套结构体里的字段：没登记的 `provider.api_key` 靠名字兜底，不显示原值。
#[tokio::test]
async fn an_unregistered_nested_secret_is_redacted_by_its_name() {
    let overrides = [
        ("show_outer.provider.api_key", json!("sentinel-api-key")),
        ("show_outer.provider.endpoint", json!("https://pay.example")),
        ("show_outer.password.max_iterations", json!(3)),
    ];
    let rows = shown(&overrides, Some("show_outer")).await;
    assert!(!rows.to_string().contains("sentinel-api-key"), "{rows}");
    let value = |key: &str| the_row(&rows, key)["value"].clone();
    assert_eq!(value("show_outer.provider.api_key"), "<redacted>");
    assert_eq!(value("show_outer.provider.endpoint"), "https://pay.example");
    assert_eq!(value("show_outer.password.max_iterations"), "3");
}

#[derive(serde::Deserialize)]
struct Outer {
    #[serde(default, rename = "label")]
    _label: String,
    /// 子 section 的键落在父 section 的 namespace 里，父 section 用 `Value` 接住它。
    #[serde(default, rename = "inner")]
    _inner: Value,
}

impl kxed_core::ConfigSection for Outer {
    const NAMESPACE: &'static str = "show_outer";
}

#[derive(serde::Deserialize)]
struct Inner {
    #[serde(default, rename = "material")]
    _material: String,
}

impl kxed_core::ConfigSection for Inner {
    const NAMESPACE: &'static str = "show_outer.inner";
}

kxed_core::config_section!(Outer);
kxed_core::config_section!(Inner, secret_keys = ["material"]);

fn rows_with_key<'a>(rows: &'a Value, key: &str) -> Vec<&'a Value> {
    rows.as_array()
        .expect("table rows")
        .iter()
        .filter(|row| row["key"] == key)
        .collect()
}

pub(super) fn the_row<'a>(rows: &'a Value, key: &str) -> &'a Value {
    match rows_with_key(rows, key).as_slice() {
        [row] => row,
        other => panic!("expected one row for {key}, got {}: {rows}", other.len()),
    }
}

pub(super) async fn shown(overrides: &[(&str, Value)], namespace: Option<&str>) -> Value {
    let mut args = ParsedArgs::new();
    if let Some(namespace) = namespace {
        args.push("namespace", namespace);
    }
    json_of(&SHOW, App::new().config(runtime_with(overrides)), args).await
}

#[tokio::test]
async fn config_show_redacts_connection_passwords_and_lists_unclaimed_keys() {
    let overrides = [
        (
            "tasks.storage.url",
            json!("postgres://kxed:sentinel-password@db/kxed"),
        ),
        ("servr.http.bind", json!("sentinel-typo")),
    ];
    let rows = shown(&overrides, None).await;
    let text = rows.to_string();
    assert!(!text.contains("sentinel-password"), "{text}");
    assert!(!text.contains("sentinel-typo"), "{text}");
    assert_eq!(the_row(&rows, "servr.http.bind")["value"], "<unclaimed>");
    assert_eq!(the_row(&rows, "server.http.bind")["value"], "127.0.0.1:0");
    assert!(text.contains("tasks.storage.url"), "{text}");
}

/// 父 section 读到的整棵子树里有子 section 的 secret：这个键只由子 section 输出一次，且不显示原值。
#[tokio::test]
async fn a_nested_section_owns_its_keys_and_its_secrets() {
    let overrides = [
        ("show_outer.label", json!("visible")),
        ("show_outer.inner.material", json!("sentinel-material")),
    ];
    for namespace in [None, Some("show_outer"), Some("show_outer.inner")] {
        let rows = shown(&overrides, namespace).await;
        let text = rows.to_string();
        assert!(!text.contains("sentinel-material"), "{namespace:?}: {text}");
        let secret = the_row(&rows, "show_outer.inner.material");
        assert_eq!(secret["value"], "<redacted>", "{namespace:?}: {text}");
    }
    let outer = shown(&overrides, Some("show_outer")).await;
    assert_eq!(the_row(&outer, "show_outer.label")["value"], "visible");
    let inner = shown(&overrides, Some("show_outer.inner")).await;
    assert!(
        rows_with_key(&inner, "show_outer.label").is_empty(),
        "{inner}"
    );
}

#[cfg(feature = "livecell-object-store")]
#[tokio::test]
async fn the_upload_token_key_is_listed_once_and_redacted() {
    let key = "c2VudGluZWwtdXBsb2FkLXRva2VuLWtleS0zMi1ieXRlcyE=";
    let overrides = [
        ("livecell.uploads.token_key", json!(key)),
        ("livecell.uploads.prefix", json!("uploads")),
    ];
    for namespace in [None, Some("livecell"), Some("livecell.uploads")] {
        let rows = shown(&overrides, namespace).await;
        let text = rows.to_string();
        assert!(!text.contains(key), "{namespace:?}: {text}");
        let secret = the_row(&rows, "livecell.uploads.token_key");
        assert_eq!(secret["value"], "<redacted>", "{namespace:?}: {text}");
    }
}

#[cfg(feature = "livecell-fly")]
#[tokio::test]
async fn the_totp_encryption_key_is_redacted() {
    let key = "5e47ae15e47ae15e47ae15e47ae15e47ae15e47ae15e47ae15e47ae15e47ae10";
    let overrides = [("fly.accounts.totp_key", json!(key))];
    for namespace in [None, Some("fly.accounts")] {
        let rows = shown(&overrides, namespace).await;
        let text = rows.to_string();
        assert!(!text.contains(key), "{namespace:?}: {text}");
        let secret = the_row(&rows, "fly.accounts.totp_key");
        assert_eq!(secret["value"], "<redacted>", "{namespace:?}: {text}");
    }
}

#[tokio::test]
async fn config_show_lists_defaults_only_with_all_and_filters_by_namespace() {
    assert_eq!(shown(&[], Some("dispatch")).await, json!([]));

    let mut namespace = ParsedArgs::new();
    namespace.push("namespace", "dispatch").set_flag("all");
    let all = json_of(&SHOW, App::new().config(runtime_with(&[])), namespace).await;
    let keys: Vec<&str> = all
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["key"].as_str())
        .collect();
    assert!(
        keys.iter().all(|key| key.starts_with("dispatch.")),
        "{keys:?}"
    );
    assert!(keys.contains(&"dispatch.timeout"), "{keys:?}");

    let prefix = shown(&[], Some("server.http")).await;
    assert_eq!(the_row(&prefix, "server.http.bind")["value"], "127.0.0.1:0");
}

/// 写错的 namespace 是用法错误并列出可选名字，不是一张空表。
#[tokio::test]
async fn an_unknown_namespace_is_a_usage_error_that_lists_the_namespaces() {
    let mut args = ParsedArgs::new();
    args.push("namespace", "dispach");
    let error = (SHOW.run)(App::new().config(runtime_with(&[])), args)
        .await
        .err()
        .expect("an unknown namespace is rejected");
    assert_eq!(error.code(), Some(USAGE_CODE));
    let message = error.to_string();
    assert!(message.contains("dispach"), "{message}");
    assert!(message.contains("dispatch"), "{message}");
}
