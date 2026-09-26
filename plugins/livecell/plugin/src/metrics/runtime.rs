//! engine 容量指标：page、session、全局回放环字节与 `max_pages` 满载拒绝次数。

use kxed_livecell::{LivecellRuntime, LivecellStats};
use std::fmt::Write as _;

/// runtime 未注册时按零值渲染，N=1 与未启用 Livecell 的进程同样保有这组时间序列。
pub fn runtime_metrics(runtime: Option<&LivecellRuntime>) -> String {
    let stats = runtime.map(LivecellRuntime::stats).unwrap_or_default();
    render(&stats)
}

fn render(stats: &LivecellStats) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# TYPE kxed_livecell_pages gauge");
    let _ = writeln!(out, "kxed_livecell_pages {}", stats.pages);
    let _ = writeln!(out, "# TYPE kxed_livecell_sessions gauge");
    let _ = writeln!(out, "kxed_livecell_sessions {}", stats.sessions);
    let _ = writeln!(out, "# TYPE kxed_livecell_replay_bytes gauge");
    let _ = writeln!(
        out,
        "kxed_livecell_replay_bytes{{ring=\"retired\"}} {}",
        stats.retired_replay_bytes
    );
    let _ = writeln!(
        out,
        "kxed_livecell_replay_bytes{{ring=\"remount\"}} {}",
        stats.remount_replay_bytes
    );
    let _ = writeln!(
        out,
        "# TYPE kxed_livecell_mount_capacity_rejected_total counter"
    );
    let _ = writeln!(
        out,
        "kxed_livecell_mount_capacity_rejected_total {}",
        stats.capacity_rejected
    );
    out
}
