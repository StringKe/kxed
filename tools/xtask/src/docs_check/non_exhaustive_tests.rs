use super::non_exhaustive::{CONFIG_EXEMPT, EXEMPT, Marked, check, listed};

const PATH: &str = "plugins/demo/src/lib.rs";
const SOURCE: &str = r#"
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PushError {
    #[non_exhaustive]
    Closed { reason: String },
}

#[non_exhaustive]
#[derive(
    Debug,
    Clone,
)]
/// 说明
pub struct ResidentSettingsError {
    pub key: String,
}

#[non_exhaustive]
pub(crate) enum HiddenError {}

#[non_exhaustive]
pub struct TopicMembers {}
"#;

fn marked_with_exemptions(source: &str) -> Marked {
    let mut marked = Marked::default();
    marked.scan(PATH, source);
    for name in EXEMPT {
        marked.scan(PATH, &format!("#[non_exhaustive]\npub enum {name} {{}}\n"));
    }
    for (path, name, _) in CONFIG_EXEMPT {
        marked.scan(path, &format!("pub struct {name} {{\n    pub a: u8,\n}}\n"));
    }
    marked
}

fn design(listed: &str, exempt: &str) -> String {
    format!(
        "# Design\n\n公开错误类型统一是 `#[non_exhaustive]`，跨 crate 的 `match` 必须带通配臂：\n\n- {listed}\n\n{exempt}不加属性，见 `LIVECELL.md`。\n"
    )
}

#[test]
fn the_scan_reads_public_items_after_stacked_attributes() {
    let mut marked = Marked::default();
    marked.scan(PATH, SOURCE);
    assert_eq!(marked.enums.iter().collect::<Vec<_>>(), ["PushError"]);
    assert_eq!(
        marked.structs.iter().collect::<Vec<_>>(),
        ["ResidentSettingsError", "TopicMembers"]
    );
}

#[test]
fn the_items_after_the_lead_line_are_marked_and_the_next_paragraph_is_unmarked() {
    let text = design(
        "core：`PushError`、`ResidentSettingsError`",
        "`TaskOutcome` 与 Fabric 的 `ConfigError` ",
    );
    let listed = listed(&text).unwrap();
    assert_eq!(listed.line, 3);
    assert_eq!(
        listed.marked.iter().collect::<Vec<_>>(),
        ["PushError", "ResidentSettingsError"]
    );
    assert_eq!(
        listed.unmarked.iter().collect::<Vec<_>>(),
        ["ConfigError", "TaskOutcome"]
    );
}

#[test]
fn both_blocks_span_their_list_items_and_stop_at_the_following_paragraph() {
    let text = "公开错误类型统一是 `#[non_exhaustive]`：\n\n- core：`PushError`\n- Task：`TaskStoreError`\n\n`TaskOutcome` 不加属性，内部合同的错误包括：\n\n- Fabric 的 `ConfigError`\n\n另一段提到的 `LaterError` 不属于清单。\n";
    let listed = listed(text).unwrap();
    assert_eq!(listed.line, 1);
    assert_eq!(
        listed.marked.iter().collect::<Vec<_>>(),
        ["PushError", "TaskStoreError"]
    );
    assert_eq!(
        listed.unmarked.iter().collect::<Vec<_>>(),
        ["ConfigError", "TaskOutcome"]
    );
}

#[test]
fn a_matching_list_passes() {
    let marked = marked_with_exemptions(SOURCE);
    let text = design("`PushError`、`ResidentSettingsError`", "`TaskOutcome` ");
    assert_eq!(check(&text, &marked), Vec::<String>::new());
}

#[test]
fn an_unlisted_enum_and_a_stale_entry_are_reported() {
    let mut marked = marked_with_exemptions(SOURCE);
    marked.scan(PATH, "#[non_exhaustive]\npub enum BroadcastError {}\n");
    let text = design(
        "`PushError`、`ResidentSettingsError`、`RetiredError`",
        "`TaskOutcome` ",
    );
    let failures = check(&text, &marked);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].starts_with("docs/concepts/DESIGN.md:3: `BroadcastError` is a public #[non_exhaustive] type but is missing from the list"), "{failures:?}");
    assert!(
        failures[1].contains("`RetiredError` is listed as #[non_exhaustive] but no public type"),
        "{failures:?}"
    );
}

#[test]
fn an_exempt_entry_that_carries_the_attribute_is_reported() {
    let marked = marked_with_exemptions(SOURCE);
    let text = design(
        "`PushError`、`ResidentSettingsError`",
        "`PushError` 以外的 `TopicMembers` ",
    );
    let failures = check(&text, &marked);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("`TopicMembers` is listed as left without #[non_exhaustive]"),
        "{failures:?}"
    );
}

#[test]
fn exemptions_must_name_unlisted_marked_enums() {
    let mut marked = Marked::default();
    marked.scan(PATH, SOURCE);
    let text = design("`PushError`、`ResidentSettingsError`", "");
    let failures = check(&text, &marked);
    assert_eq!(
        failures.len(),
        EXEMPT.len() + CONFIG_EXEMPT.len(),
        "{failures:?}"
    );
    assert!(
        failures
            .iter()
            .all(|failure| failure.contains("drop the exemption")),
        "{failures:?}"
    );
}

#[test]
fn a_public_error_enum_without_the_attribute_must_be_listed_as_left_without_it() {
    let mut marked = marked_with_exemptions(SOURCE);
    marked.scan(PATH, "#[derive(Debug)]\npub enum OutboundErr {}\npub enum Plain {}\n#[non_exhaustive]\npub enum ConfigError {}\n");
    marked.scan(
        PATH,
        "/// Fabric 内部\npub enum ConfigError {}\npub(crate) enum LocalError {}\n",
    );
    assert_eq!(
        marked.unmarked.iter().collect::<Vec<_>>(),
        ["ConfigError", "OutboundErr"]
    );
    let listed = "`PushError`、`ResidentSettingsError`、`ConfigError`";

    let failures = check(&design(listed, "`TaskOutcome` "), &marked);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("`ConfigError` is a public error type without #[non_exhaustive]"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("`OutboundErr` is a public error type without #[non_exhaustive]"),
        "{failures:?}"
    );

    let failures = check(
        &design(listed, "Fabric 的 `ConfigError` 与 `OutboundErr` "),
        &marked,
    );
    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn error_structs_follow_the_same_rules_as_error_enums() {
    let mut marked = marked_with_exemptions(SOURCE);
    marked.scan(PATH, "#[derive(Debug)]\npub struct ParseIdError;\npub struct Plain;\n#[non_exhaustive]\npub struct CallErr {\n    message: String,\n}\n");
    assert_eq!(marked.unmarked.iter().collect::<Vec<_>>(), ["ParseIdError"]);
    let failures = check(
        &design("`PushError`、`ResidentSettingsError`", "`TaskOutcome` "),
        &marked,
    );
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0]
            .contains("`CallErr` is a public #[non_exhaustive] type but is missing from the list"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("`ParseIdError` is a public error type without #[non_exhaustive]"),
        "{failures:?}"
    );

    let failures = check(
        &design(
            "`PushError`、`ResidentSettingsError`、`CallErr`",
            "`ParseIdError` ",
        ),
        &marked,
    );
    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn the_design_check_also_reports_unmarked_configs() {
    let mut marked = marked_with_exemptions(SOURCE);
    marked.scan(PATH, "pub struct OpenConfig {\n    pub a: u8,\n}\n");
    let failures = check(
        &design("`PushError`、`ResidentSettingsError`", "`TaskOutcome` "),
        &marked,
    );
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("`OpenConfig`"), "{failures:?}");
}

#[test]
fn a_missing_paragraph_is_reported() {
    let failures = check("# Design\n", &Marked::default());
    assert_eq!(failures.len(), 1);
    assert!(
        failures[0].contains("has no paragraph starting with"),
        "{failures:?}"
    );
}
