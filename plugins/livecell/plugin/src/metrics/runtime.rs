//! engine 容量与运行指标：page、session、全局回放环字节、满载拒绝、session 推送落后、待释放组件与上传结局。

use kxed_livecell::{LivecellRuntime, LivecellStats};
use std::fmt::Write as _;

/// runtime 未注册时按零值渲染，N=1 与未启用 Livecell 的进程同样保有这组时间序列。
pub fn runtime_metrics(runtime: Option<&LivecellRuntime>) -> String {
    let stats = runtime.map(LivecellRuntime::stats).unwrap_or_default();
    render(&stats)
}

fn render(stats: &LivecellStats) -> String {
    let mut out = String::new();
    gauge(&mut out, "kxed_livecell_pages", stats.pages);
    gauge(&mut out, "kxed_livecell_sessions", stats.sessions);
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
    counter(
        &mut out,
        "kxed_livecell_mount_capacity_rejected_total",
        stats.capacity_rejected,
    );
    gauge(
        &mut out,
        "kxed_livecell_retiring_components",
        stats.retiring_components,
    );
    counter(
        &mut out,
        "kxed_livecell_command_busy_rejected_total",
        stats.command_busy_rejected,
    );
    counter(
        &mut out,
        "kxed_livecell_session_push_lagged_total",
        stats.session_push_lagged,
    );
    gauge(
        &mut out,
        "kxed_livecell_upload_inflight_bytes",
        stats.upload_inflight_bytes,
    );
    counter(
        &mut out,
        "kxed_livecell_upload_budget_rejected_total",
        stats.upload_budget_rejected,
    );
    let _ = writeln!(out, "# TYPE kxed_livecell_upload_handler_total counter");
    for (outcome, value) in [
        ("ok", stats.upload_handler_ok),
        ("failed", stats.upload_handler_failed),
        ("invalid", stats.upload_handler_invalid),
        ("unavailable", stats.upload_handler_unavailable),
    ] {
        let _ = writeln!(
            out,
            "kxed_livecell_upload_handler_total{{outcome=\"{outcome}\"}} {value}"
        );
    }
    counter(
        &mut out,
        "kxed_livecell_upload_handler_micros_total",
        stats.upload_handler_micros,
    );
    let _ = writeln!(out, "# TYPE kxed_livecell_upload_discard_total counter");
    for (outcome, value) in [
        ("ok", stats.upload_discard_ok),
        ("failed", stats.upload_discard_failed),
    ] {
        let _ = writeln!(
            out,
            "kxed_livecell_upload_discard_total{{outcome=\"{outcome}\"}} {value}"
        );
    }
    counter(
        &mut out,
        "kxed_livecell_upload_cleanup_fallback_total",
        stats.upload_cleanup_fallback,
    );
    out
}

fn gauge(out: &mut String, family: &str, value: usize) {
    let _ = writeln!(out, "# TYPE {family} gauge");
    let _ = writeln!(out, "{family} {value}");
}

fn counter(out: &mut String, family: &str, value: u64) {
    let _ = writeln!(out, "# TYPE {family} counter");
    let _ = writeln!(out, "{family} {value}");
}

#[cfg(test)]
mod tests {
    use super::runtime_metrics;
    use kxed_livecell::{LivecellRuntime, UploadHandler, UploadedFile, Viewer};

    #[tokio::test]
    async fn upload_outcomes_reach_the_rendered_metrics() {
        let runtime = LivecellRuntime::default();
        runtime.upload_handler(
            UploadHandler::new(|request| async move {
                Ok(UploadedFile {
                    token: "stored/a".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: 1,
                })
            })
            .on_discard(|_file, _viewer| async { Err("bucket offline".to_string()) }),
        );
        let file = UploadedFile {
            token: "stored/a".to_string(),
            name: "a.txt".to_string(),
            content_type: "text/plain".to_string(),
            size: 1,
        };
        let _ = runtime.upload_discard(file, &Viewer::anonymous()).await;
        let _reserved = runtime.upload_reserve(8192).unwrap();
        let rendered = runtime_metrics(Some(&runtime));
        assert!(
            rendered.contains("kxed_livecell_upload_discard_total{outcome=\"failed\"} 1"),
            "{rendered}"
        );
        assert!(
            rendered.contains("kxed_livecell_upload_inflight_bytes 8192"),
            "{rendered}"
        );
        let idle = runtime_metrics(None);
        for family in [
            "kxed_livecell_retiring_components 0",
            "kxed_livecell_command_busy_rejected_total 0",
            "kxed_livecell_session_push_lagged_total 0",
            "kxed_livecell_upload_budget_rejected_total 0",
            "kxed_livecell_upload_handler_total{outcome=\"invalid\"} 0",
            "kxed_livecell_upload_handler_total{outcome=\"unavailable\"} 0",
            "kxed_livecell_upload_handler_micros_total 0",
            "kxed_livecell_upload_cleanup_fallback_total 0",
        ] {
            assert!(idle.contains(family), "{family} missing from {idle}");
        }
    }
}
