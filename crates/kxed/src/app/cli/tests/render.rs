//! 终端渲染、CJK 显示宽度对齐与语义着色回归测试。

use super::super::globals::ColorMode;
use super::super::render::{Console, style};
use super::super::text::display_width;
use crate::AppErr;
use kxed_core::command::{Output, Record, Table};

#[test]
fn cjk_wide_characters_align_table_and_record_columns() {
    assert_eq!(display_width("hello"), 5);
    assert_eq!(display_width("中文"), 4);
    assert_eq!(display_width("服务A，就绪！"), 13);

    let mut table = Table::new(["name", "status"]);
    table.push(("app-alpha", "active"));
    table.push(("用户服务", "ok"));
    table.push(("A，B", "pending"));

    let (mut console, captured) = Console::buffered();
    console.output(&Output::from(table));
    let stdout = captured.stdout();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4);

    let col2_offset = |line: &str, needle: &str| {
        let byte_pos = line.find(needle).expect("second column present");
        display_width(&line[..byte_pos])
    };
    let expected = col2_offset(lines[0], "STATUS");
    assert_eq!(col2_offset(lines[1], "active"), expected);
    assert_eq!(col2_offset(lines[2], "ok"), expected);
    assert_eq!(col2_offset(lines[3], "pending"), expected);

    let record = Record::new()
        .field("service_name", "核心网关")
        .field("env", "prod");
    let (mut console, captured) = Console::buffered();
    console.output(&Output::from(record));
    let stdout = captured.stdout();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        col2_offset(lines[0], "核心网关"),
        col2_offset(lines[1], "prod")
    );
}

#[test]
fn color_always_renders_semantic_styles_and_header_rule() {
    let mut table = Table::new(["name", "status"])
        .paged(None)
        .field("summary", "ok");
    table.push(("svc-a", "active"));
    table.push(("svc-b", "would_create"));
    table.push(("svc-c", "failed"));
    table.push(("svc-d", "skipped"));

    let (mut console, captured) = Console::buffered();
    console.configure(false, ColorMode::Always);
    console.output(&Output::from(table));
    let stdout = captured.stdout();
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines.len() >= 7, "{stdout:?}");
    assert!(
        lines[0].contains("\u{1b}[1m"),
        "bold header: {:?}",
        lines[0]
    );
    assert!(lines[1].contains('─'), "header rule: {:?}", lines[1]);
    assert!(
        lines[2].contains("\u{1b}[32mactive\u{1b}[0m"),
        "green active: {:?}",
        lines[2]
    );
    assert!(
        lines[3].contains("\u{1b}[33mwould_create\u{1b}[0m"),
        "yellow dry-run: {:?}",
        lines[3]
    );
    assert!(
        lines[4].contains("\u{1b}[31mfailed\u{1b}[0m"),
        "red failed: {:?}",
        lines[4]
    );
    assert!(
        lines[5].contains("\u{1b}[2mskipped\u{1b}[0m"),
        "dim skipped: {:?}",
        lines[5]
    );

    let record = Record::new()
        .field("state", "healthy")
        .field("mode", "dry-run")
        .note("checked");
    let (mut console, captured) = Console::buffered();
    console.configure(false, ColorMode::Always);
    console.output(&Output::from(record));
    console.dry_run_notice();
    let _ = console.error(&AppErr::new(
        kxed_core::http::StatusCode::INTERNAL_SERVER_ERROR,
        "boom",
    ));
    let stdout = captured.stdout();
    let stderr = captured.stderr();
    assert!(stdout.contains("\u{1b}[36mstate\u{1b}[0m"), "{stdout:?}");
    assert!(stdout.contains("\u{1b}[32mhealthy\u{1b}[0m"), "{stdout:?}");
    assert!(stdout.contains("\u{1b}[33mdry-run\u{1b}[0m"), "{stdout:?}");
    assert!(
        stderr.contains("\u{1b}[1m\u{1b}[36mnote:\u{1b}[0m"),
        "{stderr:?}"
    );
    assert!(
        stderr.contains("\u{1b}[1m\u{1b}[33mDRY RUN\u{1b}[0m"),
        "{stderr:?}"
    );
    assert!(
        stderr.contains("\u{1b}[1m\u{1b}[31merror:\u{1b}[0m"),
        "{stderr:?}"
    );
}

#[test]
fn color_never_and_json_emit_zero_ansi_escapes() {
    let mut table = Table::new(["name", "status"])
        .paged(None)
        .field("result", "ok")
        .note("plain note");
    table.push(("svc-a", "active"));
    table.push(("svc-b", "failed"));
    let output = Output::from(table);

    let (mut console, captured) = Console::buffered();
    console.configure(false, ColorMode::Never);
    console.output(&output);
    console.dry_run_notice();
    assert!(
        !captured.stdout().contains('\u{1b}'),
        "{}",
        captured.stdout()
    );
    assert!(!captured.stdout().contains('─'), "{}", captured.stdout());
    assert!(
        !captured.stderr().contains('\u{1b}'),
        "{}",
        captured.stderr()
    );
    assert_eq!(captured.stderr(), "note: plain note\n");

    let (mut console, captured) = Console::buffered();
    console.configure(true, ColorMode::Always);
    console.output(&output);
    console.dry_run_notice();
    assert!(
        !captured.stdout().contains('\u{1b}'),
        "{}",
        captured.stdout()
    );
    assert_eq!(captured.stderr(), "");
    let parsed: serde_json::Value = serde_json::from_str(&captured.stdout()).expect("valid JSON");
    assert_eq!(parsed["items"][0]["status"], "active");
}

#[test]
fn style_value_classifies_all_semantic_buckets() {
    for positive in [
        "ok", "active", "running", "enabled", "created", "applied", "migrated", "healthy", "ready",
        "true", "OK",
    ] {
        assert!(style::style_value(positive).is_some(), "{positive}");
    }
    for planned in [
        "would_create",
        "would_delete",
        "dry-run",
        "pending",
        "restarting",
        "draining",
        "upgraded",
        "rolled back",
    ] {
        assert!(style::style_value(planned).is_some(), "{planned}");
    }
    for negative in [
        "failed",
        "error",
        "conflict",
        "inactive",
        "disabled",
        "stopped",
        "unhealthy",
        "false",
        "corrupt",
    ] {
        assert!(style::style_value(negative).is_some(), "{negative}");
    }
    for neutral in ["exists", "unchanged", "skipped", "none", "-"] {
        assert!(style::style_value(neutral).is_some(), "{neutral}");
    }
    assert_eq!(style::style_value("custom-service"), None);
}
