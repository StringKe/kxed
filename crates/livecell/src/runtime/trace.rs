//! Livecell 运行时核心阶段（mount / event / render / diff / push / resource）的零开销 trace 上报辅助。

use kxed_core::debug_trace::{record_with, TraceEntry, TraceSeverity};
use std::time::Instant;

const PANEL_ID: &str = "livecell";

#[inline]
pub(super) fn elapsed_us(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}

pub(super) fn record_mount(
    path: &str,
    pattern: &str,
    mount_us: u64,
    render_us: u64,
    html_bytes: usize,
    assets: usize,
    topics: usize,
) {
    record_with(|| {
        TraceEntry::new(PANEL_ID, "livecell.mount", path.to_owned())
            .with_duration_us(mount_us)
            .with_field("stage", "mount")
            .with_field("channel", "http")
            .with_field("pattern", pattern)
            .with_field("bytes", html_bytes)
            .with_field("assets", assets)
            .with_field("topics", topics)
    });
    record_with(|| {
        TraceEntry::new(PANEL_ID, "livecell.render", path.to_owned())
            .with_duration_us(render_us)
            .with_field("stage", "render")
            .with_field("channel", "http")
            .with_field("bytes", html_bytes)
            .with_field("assets", assets)
    });
}

pub(super) fn capture_call_names<T>(calls: &[T], name: fn(&T) -> &str) -> Vec<String> {
    if !kxed_core::debug_trace::is_recording() {
        return Vec::new();
    }
    calls.iter().take(4).map(|c| name(c).to_owned()).collect()
}

pub(super) fn record_event(
    calls: &[String],
    updates: usize,
    operations: usize,
    revision: u64,
    started: Instant,
    failed: bool,
) {
    let duration_us = elapsed_us(started);
    record_with(|| {
        let label = if calls.is_empty() {
            format!("updates({updates})")
        } else {
            calls.join(", ")
        };
        let sev = if failed {
            TraceSeverity::Error
        } else {
            TraceSeverity::Normal
        };
        TraceEntry::new(PANEL_ID, "livecell.event", label)
            .with_duration_us(duration_us)
            .with_severity(sev)
            .with_field("stage", "event")
            .with_field("channel", "command")
            .with_field("revision", revision)
            .with_field("operations", operations)
            .with_field("updates", updates)
    });
}

pub(super) fn record_event_render(page: &str, revision: u64, html_bytes: usize, duration_us: u64) {
    record_with(|| {
        TraceEntry::new(PANEL_ID, "livecell.render", page.to_owned())
            .with_duration_us(duration_us)
            .with_field("stage", "render")
            .with_field("channel", "event")
            .with_field("bytes", html_bytes)
            .with_field("revision", revision)
    });
}

pub(super) fn record_diff_patch(ops_count: usize, html_bytes: usize, seq: u64, duration_us: u64) {
    record_with(|| {
        TraceEntry::new(
            PANEL_ID,
            "livecell.diff",
            format!("patch ({ops_count} ops)"),
        )
        .with_duration_us(duration_us)
        .with_field("stage", "diff")
        .with_field("channel", "patch")
        .with_field("strategy", "patch")
        .with_field("ops", ops_count)
        .with_field("bytes", html_bytes)
        .with_field("seq", seq)
    });
}

pub(super) fn record_diff_morph(html_bytes: usize, duration_us: u64) {
    record_with(|| {
        TraceEntry::new(
            PANEL_ID,
            "livecell.diff",
            format!("morph fallback ({html_bytes} B)"),
        )
        .with_duration_us(duration_us)
        .with_severity(TraceSeverity::Info)
        .with_field("stage", "diff")
        .with_field("channel", "morph")
        .with_field("strategy", "morph")
        .with_field("fallback", true)
        .with_field("bytes", html_bytes)
    });
}

pub(super) fn record_push(topic: &str, name: &str, subscribers: usize) {
    record_with(|| {
        TraceEntry::new(PANEL_ID, "livecell.push", format!("{topic}:{name}"))
            .with_field("stage", "push")
            .with_field("channel", "topic")
            .with_field("topic", topic)
            .with_field("subscribers", subscribers)
    });
}

pub(super) fn record_resource(count: usize) {
    if count == 0 {
        return;
    }
    record_with(|| {
        TraceEntry::new(
            PANEL_ID,
            "livecell.resource",
            format!("{count} asset descriptor(s)"),
        )
        .with_field("stage", "resource")
        .with_field("channel", "asset")
        .with_field("count", count)
    });
}
