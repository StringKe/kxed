//! 日期列合同：机器读值留在 `datetime`，人读文本可委托给闭包，按查看者时区显示时标记给 runtime 并保留 UTC 文本。

use super::tests::cell;
use super::DateColumn;
use crate::sdui::ClosureCtx;
use serde_json::json;

#[test]
fn date_cells_keep_the_machine_value_and_delegate_the_human_text() {
    let iso = cell(
        &DateColumn::make("created_at").date_only(),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        iso.contains("<time datetime=\"2026-09-05T11:22:33Z\">2026-09-05</time>"),
        "{iso}"
    );

    let formatted = cell(
        &DateColumn::make("created_at").format_state_using(|_: &ClosureCtx| "五日前"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(formatted.contains(">五日前</time>"), "{formatted}");

    let missing = cell(
        &DateColumn::make("created_at").placeholder("--"),
        json!({"created_at": null}),
    );
    assert!(missing.contains(">--</td>"), "{missing}");
    assert!(!missing.contains("<time"), "{missing}");
}

#[test]
fn viewer_time_zone_cells_mark_the_time_for_the_runtime_and_keep_the_utc_fallback() {
    let local = cell(
        &DateColumn::make("created_at")
            .viewer_time_zone()
            .prefix("at "),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        local.contains("data-livecell-local-time=\"datetime\""),
        "{local}"
    );
    assert!(
        local.contains("datetime=\"2026-09-05T11:22:33Z\""),
        "{local}"
    );
    assert!(local.contains(">2026-09-05 11:22:33 UTC</time>"), "{local}");
    assert!(local.contains("at <time"), "{local}");

    let date = cell(
        &DateColumn::make("created_at")
            .date_only()
            .viewer_time_zone(),
        json!({"created_at": "2026-09-05T23:22:33Z"}),
    );
    assert!(date.contains("data-livecell-local-time=\"date\""), "{date}");
    assert!(date.contains(">2026-09-05</time>"), "{date}");

    let custom = cell(
        &DateColumn::make("created_at")
            .viewer_time_zone()
            .format_state_using(|_: &ClosureCtx| "五日前"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(!custom.contains("data-livecell-local-time"), "{custom}");
}
