//! 场景 F（红线）：真实启动 2 个 `web` + 2 个 `worker`（无 Fabric，共享 SQLite 与 `app.key`），
//! 运行中同时 SIGTERM 停掉 1 台 `web` 并 SIGKILL 强杀正在持租约执行任务的 `worker`，
//! 验证 Livecell 原地重挂、幸存 `worker` 租约过期接管零丢单零双执行、Cron 单次触发与两台 `web` 全程零后台操作。

mod node;

use crate::support::{
    EVENT_LIMIT, POLL_INTERVAL, ProcessGuard, http_request, metric_sum, read_events,
    spawn_service_process, sqlite_url, wait_until,
};
use futures_util::{SinkExt, StreamExt};
use node::{CHILD_ENTRY, DB_ENV, LOG_ENV, PARK_MARKER_ENV, ROLE_ENV};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::Path as FsPath;

async fn spawn_role(
    dir: &FsPath,
    name: &str,
    role: &str,
    db: &FsPath,
    log: &FsPath,
    marker: &FsPath,
) -> ProcessGuard {
    let envs = [
        (ROLE_ENV, role.to_owned()),
        (DB_ENV, sqlite_url(db)),
        (LOG_ENV, log.display().to_string()),
        (PARK_MARKER_ENV, marker.display().to_string()),
    ];
    spawn_service_process(CHILD_ENTRY, name, dir, &envs).await
}

fn html_attr(html: &str, name: &str) -> String {
    let prefix = format!("{name}=\"");
    let rest = html
        .split_once(&prefix)
        .unwrap_or_else(|| panic!("missing `{name}` in html: {html}"))
        .1;
    rest.split_once('"').expect("closing quote").0.to_owned()
}

async fn wait_status_succeeded(http: SocketAddr, path: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let resp = http_request(http, "GET", path, None, None).await;
            if resp.status == 200 && resp.body.trim() == "succeeded" {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for `{path}` to succeed"));
}

async fn assert_web_zero_background_ops(web: &ProcessGuard, label: &str) {
    let metrics = http_request(
        web.management().expect("web mgmt"),
        "GET",
        "/metrics",
        None,
        None,
    )
    .await;
    assert_eq!(metrics.status, 200, "{label} /metrics");
    for op in ["claim", "cron", "prune"] {
        assert_eq!(
            metric_sum(
                &metrics.body,
                "kxed_task_storage_operation_total{",
                &format!("operation=\"{op}\""),
            ),
            0,
            "{label} must never execute `{op}`"
        );
    }
}

async fn assert_livecell_failover_and_save(
    web2: &ProcessGuard,
    old_conn: &str,
    old_page: &str,
    old_csrf: &str,
    cookie: Option<String>,
) {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}/_livecell", web2.http()))
        .await
        .expect("ws connect web-2");
    let connect = json!({
        "version": 1,
        "connection": old_conn,
        "page": old_page,
        "csrf": old_csrf,
        "revision": 1,
        "event_id": "reconnect-2w2w",
        "kind": "connect",
        "target": "connect",
        "payload": {},
        "updates": [],
        "calls": []
    });
    ws.send(tokio_tungstenite::tungstenite::Message::Text(
        connect.to_string().into(),
    ))
    .await
    .expect("send connect");
    let frame = tokio::time::timeout(EVENT_LIMIT, ws.next())
        .await
        .expect("ws frame")
        .expect("ws item")
        .expect("ws ok");
    let signal: Value = serde_json::from_str(frame.to_text().expect("text")).unwrap();
    assert_eq!(signal["effects"][0]["kind"], "remount", "{signal}");
    assert_eq!(signal["effects"][0]["reason"], "gone", "{signal}");
    let _ = ws.close(None).await;

    let remount_body = json!({
        "version": 1,
        "connection": old_conn,
        "page": old_page,
        "csrf": old_csrf,
        "revision": 1,
        "event_id": "remount-2w2w",
        "kind": "remount",
        "target": "/draft",
        "payload": {},
        "updates": [{"path": "field:subject", "value": "Rolling Deploy Notice"}],
        "calls": []
    });
    let remounted = http_request(
        web2.http(),
        "POST",
        "/_livecell",
        Some(&remount_body.to_string()),
        cookie.as_deref(),
    )
    .await;
    assert_eq!(remounted.status, 200, "remount web-2: {}", remounted.body);
    let remount_json: Value = serde_json::from_str(&remounted.body).unwrap();
    let new_cookie = remounted.set_cookie("kxed_livecell_session").or(cookie);
    assert!(
        remount_json["effects"][0]["html"]
            .as_str()
            .unwrap_or_default()
            .contains("Rolling Deploy Notice"),
        "remounted HTML must restore draft subject: {remount_json}"
    );

    let save_body = json!({
        "version": 1,
        "connection": remount_json["connection"],
        "page": remount_json["page"],
        "csrf": remount_json["csrf"],
        "revision": remount_json["revision"],
        "event_id": "save-2w2w",
        "kind": "event",
        "target": "root",
        "payload": {},
        "updates": [],
        "calls": [{"method": "save", "params": [], "metadata": {}}]
    });
    let saved = http_request(
        web2.http(),
        "POST",
        "/_livecell",
        Some(&save_body.to_string()),
        new_cookie.as_deref(),
    )
    .await;
    assert_eq!(saved.status, 200, "save on web-2: {}", saved.body);
    let saved_json: Value = serde_json::from_str(&saved.body).unwrap();
    assert_eq!(saved_json["returns"][0]["subject"], "Rolling Deploy Notice");
    assert_eq!(saved_json["returns"][0]["pid"], web2.pid());
}

/// 场景 F（红线）：2 `web` + 2 `worker` 同跑，SIGTERM 停 `web-1` 且 SIGKILL 强杀持租约 `worker`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenario_f_two_web_two_worker_survives_web_sigterm_and_worker_sigkill() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("two_web_two_worker.sqlite");
    let log = dir.path().join("two_web_two_worker.log");
    let marker = dir.path().join("park_once.flag");

    let web1 = spawn_role(dir.path(), "2w2w-web-1", "web", &db, &log, &marker).await;
    let web2 = spawn_role(dir.path(), "2w2w-web-2", "web", &db, &log, &marker).await;
    let worker1 = spawn_role(dir.path(), "2w2w-worker-1", "worker", &db, &log, &marker).await;
    let worker2 = spawn_role(dir.path(), "2w2w-worker-2", "worker", &db, &log, &marker).await;
    let worker_pids = BTreeSet::from([worker1.pid(), worker2.pid()]);
    assert_eq!(
        BTreeSet::from([web1.pid(), web2.pid(), worker1.pid(), worker2.pid()]).len(),
        4
    );

    // 1. `web-1` 挂载 Livecell 表单、填写草稿并提交常规任务与持租约慢任务。
    let initial = http_request(web1.http(), "GET", "/draft", None, None).await;
    assert_eq!(initial.status, 200, "GET /draft: {}", initial.body);
    assert!(
        initial
            .body
            .contains("data-livecell-restore=\"field:subject\""),
        "web-1 must auto-enable livecell.recovery=auto: {}",
        initial.body
    );
    let cookie = initial.set_cookie("kxed_livecell_session");
    let old_page = html_attr(&initial.body, "data-livecell-page");
    let old_conn = html_attr(&initial.body, "data-livecell-connection");
    let old_csrf = html_attr(&initial.body, "data-livecell-csrf");

    let edit = json!({
        "version": 1,
        "connection": old_conn,
        "page": old_page,
        "csrf": old_csrf,
        "revision": 0,
        "event_id": "edit-draft-1",
        "kind": "event",
        "target": "root",
        "payload": {},
        "updates": [{"path": "field:subject", "value": "Rolling Deploy Notice"}],
        "calls": []
    });
    let edited = http_request(
        web1.http(),
        "POST",
        "/_livecell",
        Some(&edit.to_string()),
        cookie.as_deref(),
    )
    .await;
    assert_eq!(edited.status, 200, "edit draft on web-1: {}", edited.body);

    let before_id = http_request(
        web1.http(),
        "POST",
        "/submit-job/before-failover",
        None,
        None,
    )
    .await
    .body
    .trim()
    .to_owned();
    wait_status_succeeded(web1.http(), &format!("/job-status/{before_id}")).await;

    let lease_resp = http_request(
        web1.http(),
        "POST",
        "/submit-lease/crash-recovery",
        None,
        None,
    )
    .await;
    assert_eq!(
        lease_resp.status, 200,
        "submit lease job: {}",
        lease_resp.body
    );
    let lease_id = lease_resp.body.trim().to_owned();

    // 2. 等待某台 `worker` 持租约挂起，核查 `web-1` 零后台操作，随后 SIGKILL 持租约 `worker` 并 SIGTERM `web-1`。
    wait_until("one worker parks on crash-recovery", || {
        read_events(&log)
            .iter()
            .any(|line| line.starts_with("parked crash-recovery "))
    })
    .await;
    let victim_pid: u32 = read_events(&log)
        .iter()
        .find_map(|line| {
            line.strip_prefix("parked crash-recovery ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("victim worker pid");
    assert!(worker_pids.contains(&victim_pid));
    assert_web_zero_background_ops(&web1, "web-1").await;

    let survivor = if worker1.pid() == victim_pid {
        worker1.kill_immediately();
        worker2
    } else {
        worker2.kill_immediately();
        worker1
    };
    let survivor_pid = survivor.pid();
    assert_ne!(survivor_pid, victim_pid);
    web1.stop_gracefully().await;

    // 3. 验证 (a)：Livecell 切到 `web-2` 收到 Remount、原地恢复草稿并成功保存。
    assert_livecell_failover_and_save(&web2, &old_conn, &old_page, &old_csrf, cookie).await;

    // 4. 验证 (b) 与 (c)：幸存 `worker` 在短租约过期后接管并唯一完成 `crash-recovery`，新任务与 Cron 正常延续。
    wait_status_succeeded(web2.http(), &format!("/lease-status/{lease_id}")).await;
    let after_id = http_request(
        web2.http(),
        "POST",
        "/submit-job/after-failover",
        None,
        None,
    )
    .await
    .body
    .trim()
    .to_owned();
    wait_status_succeeded(web2.http(), &format!("/job-status/{after_id}")).await;
    wait_until("survivor worker fires cron", || {
        read_events(&log)
            .iter()
            .filter(|line| line.starts_with("cron "))
            .count()
            >= 2
    })
    .await;

    let mut cron_ids = BTreeSet::new();
    let mut completed_crash = Vec::new();
    let mut completed_jobs = Vec::new();
    for line in read_events(&log) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 3 {
            continue;
        }
        let pid: u32 = parts[2].parse().expect("pid");
        assert!(
            worker_pids.contains(&pid),
            "only workers ({worker_pids:?}) may run jobs/crons, got: {line}"
        );
        match parts[0] {
            "completed" => completed_crash.push((parts[1].to_owned(), pid)),
            "job" => completed_jobs.push((parts[1].to_owned(), pid)),
            "cron" => assert!(
                cron_ids.insert(parts[1].to_owned()),
                "duplicate cron occurrence: {line}"
            ),
            _ => {}
        }
    }
    assert_eq!(
        completed_crash,
        vec![("crash-recovery".to_owned(), survivor_pid)],
        "crashed lease job must be recovered strictly once by survivor worker"
    );
    assert_eq!(
        completed_jobs.len(),
        2,
        "both normal jobs must execute strictly once: {completed_jobs:?}"
    );
    assert!(
        completed_jobs
            .iter()
            .any(|(label, pid)| label == "after-failover" && *pid == survivor_pid)
    );

    // 5. 验证 (d)：`web-2` 全程零 `claim` / `cron` / `prune`。
    assert_web_zero_background_ops(&web2, "web-2").await;

    survivor.stop_gracefully().await;
    web2.stop_gracefully().await;
}
