use super::fields::failures;

fn check(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    failures("crates/x/src/lib.rs", &lines)
}

#[test]
fn error_operation_and_millisecond_fields_pass() {
    let source = "tracing::warn!(error = %e, operation = ?op, kind = ?kind, elapsed_ms = started.elapsed().as_millis() as u64, \"x\");\nconst SQL: &str = \"UPDATE t SET lease_owner = ?, lease_until = ? WHERE id = ?\";\n// tracing::warn!(detail = %e);\n";
    assert_eq!(check(source), Vec::<String>::new());
}

#[test]
fn renamed_fields_and_debug_durations_fail() {
    let source = "tracing::warn!(detail = %error, \"x\");\n    op = ?op,\ntracing::warn!(elapsed = ?started.elapsed(), \"x\");\ntracing::warn!(limit = ?self.config.command_timeout, budget = ?budget, \"x\");\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/lib.rs:1: tracing field `detail` is written `error`",
            "crates/x/src/lib.rs:2: tracing field `op` is written `operation`",
            "crates/x/src/lib.rs:3: tracing field `elapsed` prints a duration with Debug; log whole milliseconds as `<name>_ms = <duration>.as_millis() as u64`",
            "crates/x/src/lib.rs:4: tracing field `limit` prints a duration with Debug; log whole milliseconds as `<name>_ms = <duration>.as_millis() as u64`",
            "crates/x/src/lib.rs:4: tracing field `budget` prints a duration with Debug; log whole milliseconds as `<name>_ms = <duration>.as_millis() as u64`",
        ]
    );
}

#[test]
fn renamed_fields_without_a_sigil_fail() {
    let source = "tracing::warn!(\n    detail = cause.detail.as_deref(),\n    err = detail.map(tracing::field::display),\n    op = name,\n    \"x\"\n);\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/lib.rs:2: tracing field `detail` is written `error`",
            "crates/x/src/lib.rs:3: tracing field `err` is written `error`",
            "crates/x/src/lib.rs:4: tracing field `op` is written `operation`",
        ]
    );
}

#[test]
fn renamed_shorthand_fields_fail() {
    let source =
        "tracing::warn!(%detail, suppressed, \"x\");\ntracing::debug!(\n    ?op,\n    %err\n);\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/lib.rs:1: tracing field `detail` is written `error`",
            "crates/x/src/lib.rs:3: tracing field `op` is written `operation`",
            "crates/x/src/lib.rs:4: tracing field `err` is written `error`",
        ]
    );
}

#[test]
fn bindings_named_like_renamed_fields_pass() {
    let source = "let detail = format!(\"{kind}\");\nlet mut op = Operation::Read;\nif let Some(err) = error.source() {}\npub(crate) const op = 1;\nstatic detail = \"x\";\ntracing::warn!(error = cause.detail.as_deref(), operation = name, \"x\");\ntracing::warn!(error = %detail, operation = ?op, %reason, \"50%done\");\nlet done = load(op)?;\n";
    assert_eq!(check(source), Vec::<String>::new());
}

#[test]
fn bare_debug_duration_text_fails() {
    let source = "    AuthError::unavailable_detailed(Cause::StoreTimeout, format_args!(\"{:?}\", self.timeout))\nlet detail = format!(\"{:?}\", self.timeout);\nlet text = format!(\"{elapsed:#?}\");\n";
    let message = "is formatted as bare Debug text, which ends up as a log field value; write whole milliseconds as `format!(\"{} ms\", <duration>.as_millis())`";
    assert_eq!(
        check(source),
        [
            format!("crates/x/src/lib.rs:1: `self.timeout` {message}"),
            format!("crates/x/src/lib.rs:2: `self.timeout` {message}"),
            format!("crates/x/src/lib.rs:3: `elapsed` {message}"),
        ]
    );
}

#[test]
fn millisecond_text_prose_and_other_debug_values_pass() {
    let source = "format_args!(\"exceeded {} ms\", self.timeout.as_millis())\nformat!(\"the check timed out after {timeout:?}\")\nformat!(\"{:?}\", self.kind)\nwrite!(formatter, \"{duration:?}\")\nformat!(\"{name:?}\")\n";
    assert_eq!(check(source), Vec::<String>::new());
}
