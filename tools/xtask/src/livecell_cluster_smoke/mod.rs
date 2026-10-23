mod assert;
mod inflight;
mod notify;
mod publish;
mod remount;
mod reply;
mod spawn;
mod ws;

use anyhow::{bail, Result};
use assert::{
    assert_cluster_push_fanout, assert_forward_metrics, assert_forwarded_event,
    assert_forwarded_upload, assert_fresh_mount_after_kill, wait_for_convergence, wait_for_mount,
};
use spawn::{http_a, http_b, ClusterNodes};
use std::path::Path;
use std::time::Duration;

pub use spawn::{build_example, ports};

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("livecell-cluster-smoke requires POSIX signal semantics");
    }
    spawn::require_ports_available()?;
    let binary = spawn::build_example()?;
    spawn::require_ports_available()?;

    let temp_dir = tempfile::Builder::new()
        .prefix("kxed-livecell-cluster-smoke-")
        .tempdir()?;
    let shared_dir = temp_dir.path().join("shared");
    std::fs::create_dir_all(&shared_dir)?;
    let log_dir = temp_dir.path().join("logs");
    std::fs::create_dir_all(&log_dir)?;

    let mut nodes = spawn::spawn_nodes(&binary, &shared_dir, &log_dir)?;
    let result = run_assertions(&mut nodes, &shared_dir);

    if let Err(error) = result {
        spawn::force_cleanup(&mut nodes);
        print_log("Node A", &nodes.log_a);
        print_log("Node B", &nodes.log_b);
        return Err(error);
    }
    spawn::require_ports_available()?;
    println!("PASS: livecell-cluster-smoke");
    Ok(())
}

fn run_assertions(nodes: &mut ClusterNodes, shared_dir: &Path) -> Result<()> {
    let page_a = wait_for_mount(http_a(), "Node A")?;
    let page_b = wait_for_mount(http_b(), "Node B")?;
    wait_for_convergence(&[http_a(), http_b()], 2)?;

    assert_forwarded_event(http_b(), &page_a)?;
    assert_forwarded_upload(http_b(), &page_a, shared_dir, 1)?;
    assert_forward_metrics(http_b())?;
    let mut socket_b = assert_cluster_push_fanout(&page_b)?;
    publish::assert_cluster_publish(&mut socket_b)?;
    drop(socket_b);

    let mut alice = notify::SignedIn::open(nodes)?;
    notify::assert_recipient_notify(&mut alice)?;
    notify::assert_notify_while_stopped(nodes, &mut alice)?;
    drop(alice);

    let uploading = wait_for_mount(http_a(), "Node A")?;
    let upload = inflight::start(http_b(), &uploading)?;
    crate::support::process::send_sigkill(&nodes.process_a)?;
    let _ = nodes.process_a.wait();
    notify::assert_notify_after_kill()?;
    upload.finish()?;
    inflight::assert_no_partial_file(shared_dir)?;

    remount::assert_remount_signal_after_kill(http_b(), &page_a)?;
    let (remounted, revision) = remount::assert_remount_restores_form_state(http_b(), &page_a)?;
    remount::assert_remount_replay_is_idempotent(http_b(), &page_a, &remounted.token)?;
    assert_forwarded_upload(http_b(), &remounted, shared_dir, revision)?;
    assert_fresh_mount_after_kill(http_b(), &page_a.token, &page_b.token)?;
    notify::assert_notify_after_restart(nodes)?;

    // 关停预算是进程级 shutdown_timeout（12s），begin_drain 只从中切一段而不追加
    // 窗口；断言窗口必须大于它，否则慢机器上会把合同内的关停判成失败。
    let budget = Duration::from_secs(20);
    crate::support::process::stop_cleanly(&mut nodes.process_b, budget)?;
    crate::support::process::stop_cleanly(&mut nodes.process_a, budget)
}

fn print_log(name: &str, path: &Path) {
    eprintln!("=== {name} Log ===");
    eprintln!("{}", crate::support::failure_log_tail(path));
}
