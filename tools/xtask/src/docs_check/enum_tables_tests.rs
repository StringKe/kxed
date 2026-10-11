use super::enum_tables::{check_errors, check_session, error_table, session_values, Enums};

const SOURCE: &str = r#"
#[non_exhaustive]
#[derive(Debug)]
pub enum AuthorizationError {
    /// 策略拒绝；只由 [`AuthorizationService::authorize`] 返回。
    Forbidden,
    #[error("invalid {0}")]
    InvalidRequest(String),
    Limited { retry_after: Duration },
    // Retired,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionBackendKind {
    Auto,
    Memory,
    Redis,
    Database,
}
"#;

const SPEC: &str = "# Spec\n\n| 错误 | 变体 | HTTP 状态 | code |\n|---|---|---|---|\n| `AuthorizationError` | `Forbidden`（只由 `Authorize` 返回）、`InvalidRequest` | 403、400 | `forbidden`、`authorization_invalid_request` |\n| `AuthorizationError` | `Limited`：调用方 `Settled` | 429 | `rate_limited` |\n\n正文\n";

const DESIGN: &str = "| 插件 | 依赖 | 设计 |\n|---|---|---|\n| `SessionPlugin` | Tower Sessions | `new()` 按 `session.backend` 的 `auto`、`memory`、`redis`、`database` 选 store；`sql(store)` 自带 store |\n";

fn enums() -> Enums {
    let mut enums = Enums::default();
    enums.scan(SOURCE);
    enums
}

#[test]
fn the_table_reads_variants_before_the_colon_and_outside_parentheses() {
    let table = error_table(SPEC).unwrap();
    let (line, listed) = &table["AuthorizationError"];
    assert_eq!(*line, 5);
    assert_eq!(
        listed.iter().collect::<Vec<_>>(),
        ["Forbidden", "InvalidRequest", "Limited"]
    );
}

#[test]
fn a_table_matching_the_enum_passes() {
    assert_eq!(check_errors(SPEC, &enums()), Vec::<String>::new());
}

#[test]
fn a_variant_missing_from_the_table_and_a_stale_entry_are_reported() {
    let spec = SPEC.replace("`Forbidden`（只由 `Authorize` 返回）、", "`Retired`、");
    let failures = check_errors(&spec, &enums());
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/SPEC.md:5: `AuthorizationError::Forbidden` is missing"),
        "{failures:?}"
    );
    assert!(
        failures[1]
            .contains("`AuthorizationError::Retired` is listed but the enum has no such variant"),
        "{failures:?}"
    );
}

#[test]
fn an_error_without_a_production_enum_is_reported() {
    let spec = SPEC.replace(
        "| `AuthorizationError` | `Limited`",
        "| `CsrfError` | `Limited`",
    );
    let failures = check_errors(&spec, &enums());
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("no production `pub enum CsrfError`")),
        "{failures:?}"
    );
}

#[test]
fn a_missing_table_is_reported() {
    let failures = check_errors("# Spec\n", &enums());
    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("has no error table"), "{failures:?}");
}

#[test]
fn session_values_stop_at_the_first_non_value() {
    let (line, values) = session_values(DESIGN).unwrap();
    assert_eq!(line, 3);
    assert_eq!(
        values.iter().collect::<Vec<_>>(),
        ["auto", "database", "memory", "redis"]
    );
}

#[test]
fn session_values_follow_the_backend_enum() {
    assert_eq!(check_session(DESIGN, &enums()), Vec::<String>::new());
    let design = DESIGN.replace("、`database`", "");
    let failures = check_session(&design, &enums());
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/DESIGN.md:3: `SessionBackendKind::database` is missing"),
        "{failures:?}"
    );
}
