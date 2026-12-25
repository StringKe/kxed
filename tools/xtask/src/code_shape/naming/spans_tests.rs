use super::spans::{FACADE_SPANS, failures_in, name_failures};

#[test]
fn span_names_are_dotted_domain_actions() {
    let good = [
        "let span = tracing::info_span!(\"http.request\", method = %m);",
        "let attempt = tracing::info_span!(",
        "    parent: &run,",
        "    \"task.attempt\",",
        "let s = tracing::span!(target: \"kxed::task\", Level::INFO, \"task.run\");",
        "// info_span!(\"legacy\")",
        ".and_then(|parent| kxed_core::trace::instrument(parent, \"event.handle\"))",
    ];
    assert!(name_failures("capabilities/x/src/trace.rs", &good).is_empty());
    let bad = [
        "let span = info_span!(\"http_request\");",
        "let span = debug_span!(\"connection\");",
        ".and_then(|parent| kxed_core::trace::instrument(&parent, \"remote\"))",
    ];
    assert_eq!(
        name_failures("crates/x/src/trace.rs", &bad),
        [
            "crates/x/src/trace.rs:1: span `http_request` is not a dotted lowercase `<domain>.<action>` name",
            "crates/x/src/trace.rs:2: span `connection` is not a dotted lowercase `<domain>.<action>` name",
            "crates/x/src/trace.rs:3: span `remote` is not a dotted lowercase `<domain>.<action>` name",
        ]
    );
}

const FACADE: &str = r#"fn instrument(parent: &TraceContext, name: &'static str) -> tracing::Span {
    let span = match name {
        "event.handle" => tracing::info_span!("event.handle"),
        "task.run" => tracing::info_span!("task.run"),
        _ => return tracing::Span::none(),
    };"#;

const EVENT: &str =
    r#"        .and_then(|parent| kxed_core::trace::instrument(parent, "event.handle"))"#;
const TASK: &str = r#"            .and_then(|parent| {
                kxed_core::trace::instrument(
                    parent,
                    "task.run",
                )
            })"#;

#[test]
fn every_instrumented_name_has_an_arm_that_creates_the_same_span() {
    let sources = [
        (FACADE_SPANS, FACADE),
        ("capabilities/event/src/fanout/runner.rs", EVENT),
        ("capabilities/task/src/runtime/trace.rs", TASK),
    ];
    assert_eq!(failures_in(&sources), Vec::<String>::new());
}

#[test]
fn a_name_without_an_arm_and_an_arm_without_a_caller_both_fail() {
    let search = r#"    let span = kxed_core::trace::instrument(&parent, "search.sync");"#;
    let sources = [
        (FACADE_SPANS, FACADE),
        ("capabilities/event/src/fanout/runner.rs", EVENT),
        ("plugins/search/src/sync.rs", search),
    ];
    assert_eq!(
        failures_in(&sources),
        [
            format!(
                "plugins/search/src/sync.rs:1: `trace::instrument` names `search.sync` but {FACADE_SPANS} has no `\"search.sync\" => tracing::info_span!(\"search.sync\")` arm, so no span is created"
            ),
            format!(
                "{FACADE_SPANS}:4: arm `task.run` has no `trace::instrument(.., \"task.run\")` caller; remove the arm"
            ),
        ]
    );
}

#[test]
fn an_arm_whose_span_literal_differs_from_its_key_fails() {
    let facade = r#"        "event.handle" => tracing::info_span!("event.handel"),"#;
    let sources = [
        (FACADE_SPANS, facade),
        ("capabilities/event/src/fanout/runner.rs", EVENT),
    ];
    assert_eq!(
        failures_in(&sources),
        [format!(
            "{FACADE_SPANS}:1: arm `event.handle` creates span `event.handel`; the arm and its span literal are the same name"
        )]
    );
}
