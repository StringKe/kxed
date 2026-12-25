//! engine 容量与运行指标：page、session、全局回放环字节、满载拒绝、session 推送落后、待释放组件与上传结局。

use super::{header, seconds};
use kxed_livecell::{LivecellMetricsSnapshot, LivecellRuntime};
use std::fmt::Write as _;

/// runtime 未注册时按零值渲染，N=1 与未启用 Livecell 的进程同样保有这组时间序列。
pub fn runtime_metrics(runtime: Option<&LivecellRuntime>) -> String {
    let stats = runtime
        .map(LivecellRuntime::metrics_snapshot)
        .unwrap_or_default();
    let mut out = render(&stats);
    header(
        &mut out,
        "kxed_livecell_i18n_miss_total",
        "Livecell message keys rendered as the key itself because no catalog defines them, by page locale.",
        "counter",
    );
    let missing = runtime
        .and_then(LivecellRuntime::catalog)
        .map(kxed_livecell::Catalog::miss_total)
        .unwrap_or_default();
    for (locale, count) in missing {
        let _ = writeln!(
            out,
            "kxed_livecell_i18n_miss_total{{locale=\"{locale}\"}} {count}"
        );
    }
    out
}

fn render(stats: &LivecellMetricsSnapshot) -> String {
    let mut out = String::new();
    gauge(
        &mut out,
        "kxed_livecell_pages",
        "Livecell pages held in this process.",
        stats.pages,
    );
    gauge(
        &mut out,
        "kxed_livecell_sessions",
        "Livecell sessions held in this process.",
        stats.sessions,
    );
    header(
        &mut out,
        "kxed_livecell_replay_bytes",
        "Bytes held by the process-wide Livecell replay rings, by ring name.",
        "gauge",
    );
    let _ = writeln!(
        out,
        "kxed_livecell_replay_bytes{{name=\"retired\"}} {}",
        stats.retired_replay_bytes
    );
    let _ = writeln!(
        out,
        "kxed_livecell_replay_bytes{{name=\"remount\"}} {}",
        stats.remount_replay_bytes
    );
    counter(
        &mut out,
        "kxed_livecell_mount_capacity_reject_total",
        "Livecell mounts rejected because max_pages was reached.",
        stats.mount_capacity_reject_total,
    );
    gauge(
        &mut out,
        "kxed_livecell_retiring_components",
        "Retired Livecell components waiting for drop_component.",
        stats.retiring_components,
    );
    counter(
        &mut out,
        "kxed_livecell_command_busy_reject_total",
        "Livecell commands rejected as busy before execution.",
        stats.command_busy_reject_total,
    );
    counter(
        &mut out,
        "kxed_livecell_session_push_lag_total",
        "Livecell session pushes replaced by a lag marker because the byte budget was full.",
        stats.session_push_lag_total,
    );
    for (family, help, value) in [
        (
            "kxed_livecell_retiring_overflow_total",
            "Retired Livecell components dropped without drop_component because the retiring queue was full.",
            stats.retiring_overflow_total,
        ),
        (
            "kxed_livecell_drop_timeout_total",
            "Livecell drop_component calls abandoned after drop_timeout.",
            stats.drop_timeout_total,
        ),
        (
            "kxed_livecell_command_timeout_total",
            "Livecell commands and read-only queries that exceeded command_timeout and retired their page.",
            stats.command_timeout_total,
        ),
        (
            "kxed_livecell_command_lock_timeout_total",
            "Livecell waits for a page lock that exceeded command_timeout.",
            stats.command_lock_timeout_total,
        ),
        (
            "kxed_livecell_mount_timeout_total",
            "Livecell component mounts that exceeded command_timeout.",
            stats.mount_timeout_total,
        ),
        (
            "kxed_livecell_navigation_unavailable_total",
            "Livecell navigations rejected as busy because the authorization backend was unavailable.",
            stats.navigation_unavailable_total,
        ),
        (
            "kxed_livecell_async_load_drop_total",
            "Livecell load_async results that never reached info: serialization failure, panic or a failed page authorization check.",
            stats.async_load_drop_total,
        ),
    ] {
        counter(&mut out, family, help, value);
    }
    gauge(
        &mut out,
        "kxed_livecell_upload_in_flight_bytes",
        "Livecell upload bytes currently reserved.",
        stats.upload_in_flight_bytes,
    );
    counter(
        &mut out,
        "kxed_livecell_upload_budget_reject_total",
        "Livecell uploads rejected because the byte budget was exhausted.",
        stats.upload_budget_reject_total,
    );
    header(
        &mut out,
        "kxed_livecell_upload_handler_total",
        "Livecell UploadHandler calls by outcome.",
        "counter",
    );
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
    header(
        &mut out,
        "kxed_livecell_upload_handler_seconds_total",
        "Time spent in the Livecell UploadHandler.",
        "counter",
    );
    let _ = writeln!(
        out,
        "kxed_livecell_upload_handler_seconds_total {}",
        seconds(stats.upload_handler_nanos_total / 1_000)
    );
    header(
        &mut out,
        "kxed_livecell_upload_discard_total",
        "Livecell upload discard callbacks by outcome.",
        "counter",
    );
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
        "Livecell upload cleanups spawned outside the plugin task group.",
        stats.upload_cleanup_fallback_total,
    );
    gauge(
        &mut out,
        "kxed_livecell_upload_store_degraded",
        "1 when this process is clustered and the UploadHandler does not declare shared storage.",
        usize::from(stats.upload_store_degraded),
    );
    out
}

fn gauge(out: &mut String, family: &str, help: &str, value: usize) {
    header(out, family, help, "gauge");
    let _ = writeln!(out, "{family} {value}");
}

fn counter(out: &mut String, family: &str, help: &str, value: u64) {
    header(out, family, help, "counter");
    let _ = writeln!(out, "{family} {value}");
}

#[cfg(test)]
mod tests {
    use super::runtime_metrics;
    use kxed_livecell::{LivecellRuntime, UploadHandler, UploadedFile, Viewer};

    #[tokio::test]
    async fn upload_outcomes_reach_the_rendered_metrics() {
        let runtime = LivecellRuntime::default();
        runtime.set_upload_handler(
            UploadHandler::new(|request| async move {
                Ok(UploadedFile {
                    token: "stored/a".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: 1,
                })
            })
            .on_discard(|_file, _viewer| async {
                Err(kxed_livecell::LiveError::unavailable("bucket offline"))
            }),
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
            rendered.contains("kxed_livecell_upload_in_flight_bytes 8192"),
            "{rendered}"
        );
        let idle = runtime_metrics(None);
        for family in [
            "kxed_livecell_retiring_components 0",
            "kxed_livecell_command_busy_reject_total 0",
            "kxed_livecell_session_push_lag_total 0",
            "kxed_livecell_retiring_overflow_total 0",
            "kxed_livecell_drop_timeout_total 0",
            "kxed_livecell_command_timeout_total 0",
            "kxed_livecell_command_lock_timeout_total 0",
            "kxed_livecell_mount_timeout_total 0",
            "kxed_livecell_navigation_unavailable_total 0",
            "kxed_livecell_async_load_drop_total 0",
            "kxed_livecell_upload_budget_reject_total 0",
            "kxed_livecell_upload_handler_total{outcome=\"invalid\"} 0",
            "kxed_livecell_upload_handler_total{outcome=\"unavailable\"} 0",
            "kxed_livecell_upload_handler_seconds_total 0.000000",
            "kxed_livecell_upload_cleanup_fallback_total 0",
            "kxed_livecell_upload_store_degraded 0",
        ] {
            assert!(idle.contains(family), "{family} missing from {idle}");
        }
        for line in idle.lines().filter(|line| line.starts_with("# TYPE ")) {
            let family = line.split(' ').nth(2).unwrap();
            assert!(idle.contains(&format!("# HELP {family} ")), "{family}");
        }
    }

    /// 快照字段是纳秒：handler 至少停留 `HOLD`，累计值不低于它；导出的是同一个累计值换成的秒数。
    #[tokio::test]
    async fn upload_handler_time_is_counted_in_nanos_and_exported_in_seconds() {
        const HOLD: std::time::Duration = std::time::Duration::from_millis(20);
        let runtime = LivecellRuntime::default();
        runtime.set_upload_handler(UploadHandler::new(|request| async move {
            tokio::time::sleep(HOLD).await;
            Ok(UploadedFile {
                token: "stored/held".to_string(),
                name: request.name,
                content_type: request.content_type,
                size: 1,
            })
        }));
        let credentials = kxed_livecell::UploadCredentials {
            page: "page".to_string(),
            connection: "connection".to_string(),
            csrf: "csrf".to_string(),
            revision: 0,
            field: "file".to_string(),
            name: "held.txt".to_string(),
            content_type: "text/plain".to_string(),
        };
        let viewer = Viewer::anonymous();
        runtime
            .upload_via_handler(credentials, b"k".to_vec(), &viewer)
            .await
            .unwrap();
        let nanos = runtime.metrics_snapshot().upload_handler_nanos_total;
        assert!(u128::from(nanos) >= HOLD.as_nanos(), "{nanos}");
        let rendered = runtime_metrics(Some(&runtime));
        let exported: f64 = rendered
            .lines()
            .find_map(|line| line.strip_prefix("kxed_livecell_upload_handler_seconds_total "))
            .unwrap()
            .parse()
            .unwrap();
        let expected = nanos as f64 / 1e9;
        assert!(
            (exported - expected).abs() <= 1e-6,
            "{exported} != {expected}"
        );
    }

    #[test]
    fn missing_message_keys_are_counted_per_locale() {
        let runtime = LivecellRuntime::default();
        let catalog = kxed_livecell::Catalog::builder()
            .add_ftl("en", "greeting = Hello")
            .unwrap()
            .build();
        let en = kxed_livecell::Locale::en();
        runtime.i18n(catalog, en.clone(), vec![en.clone()]).unwrap();
        runtime.catalog().unwrap().message(&en, "absent");
        let rendered = runtime_metrics(Some(&runtime));
        assert!(
            rendered.contains("kxed_livecell_i18n_miss_total{locale=\"en\"} 1\n"),
            "{rendered}"
        );
        assert!(runtime_metrics(None).contains("# TYPE kxed_livecell_i18n_miss_total counter"));
    }

    #[test]
    fn a_degraded_upload_store_is_exported_as_a_gauge() {
        let runtime = LivecellRuntime::default();
        let before = runtime_metrics(Some(&runtime));
        assert!(
            before.contains("kxed_livecell_upload_store_degraded 0\n"),
            "{before}"
        );
        runtime.report_upload_store_degraded();
        let after = runtime_metrics(Some(&runtime));
        assert!(
            after.contains("kxed_livecell_upload_store_degraded 1\n"),
            "{after}"
        );
    }
}
