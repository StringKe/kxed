mod client;
mod process;

use super::volume::Volume;
use crate::fly_cluster::{browser::Browser, livecell};
use crate::support::{
    self,
    process::{ensure_running, stop_cleanly},
};
use anyhow::{Result, ensure};
use client::{BODY_IDLE, BODY_TOTAL, HANDLER, PAYLOAD, Request};
use std::path::Path;
use std::time::Duration;

const RECOVERY: Duration = Duration::from_secs(30);

pub fn run() -> Result<()> {
    if let Some(reason) = super::missing_condition() {
        anyhow::bail!("Livecell slow-disk requires {reason}");
    }
    let binary = crate::livecell_cluster_smoke::build_example()?;
    let volume = Volume::create()?;
    let logs = tempfile::Builder::new()
        .prefix("kxed-livecell-slow-disk-")
        .tempdir()?;
    let log = logs.path().join("application.log");
    let (mut child, port) = process::launch(&binary, volume.dir(), &log)?;
    let result = scenario(port, child.id(), &volume)
        .and_then(|()| ensure_running(&mut child, "livecell-cluster"))
        .and_then(|()| stop_cleanly(&mut child, RECOVERY));
    if result.is_err() {
        eprintln!("{}", support::failure_log_tail(&log));
    }
    result?;
    println!("PASS: Livecell slow-disk body timeout, page isolation, on_discard and recovery");
    Ok(())
}

fn scenario(port: u16, pid: u32, volume: &Volume) -> Result<()> {
    let mut browser = Browser::new(port);
    process::until(
        || Ok(livecell::mount(&mut browser, "/").is_ok()),
        "Livecell readiness",
    )?;
    let (uploading, _) = livecell::mount(&mut browser, "/")?;
    let (mut other, _) = livecell::mount(&mut browser, "/")?;
    let (slow_page, _) = livecell::mount(&mut browser, "/")?;
    let orphan = volume.dir().join(format!("{}-cancel.png", uploading.token));
    Request::start(&browser, &uploading, "cancel.png", false)?.finish(200, BODY_TOTAL)?;
    ensure!(
        std::fs::read(&orphan)? == PAYLOAD,
        "baseline file contents mismatch"
    );
    println!("PASS: baseline upload persisted {} bytes", PAYLOAD.len());
    println!(
        "deadlines: body_idle={BODY_IDLE:?}, body_total={BODY_TOTAL:?}, handler={HANDLER:?}; defaults: crates/kxed/src/runtime/config/server/http.rs:38-41 (30s, 300s, 30s)"
    );

    let frozen = volume.freeze()?;
    let assertions = (|| -> Result<()> {
        let pending = Request::start(&browser, &uploading, "cancel.png", false)?;
        process::until(
            || process::blocked_writer(pid, 1),
            "writer blocked by fsfreeze",
        )?;
        let slow = Request::page_event(&browser, &slow_page, "slow-page", "save-to-disk")?;
        process::until(
            || process::blocked_writer(pid, 2),
            "page and upload writers blocked by fsfreeze",
        )?;
        let elapsed = client::event(&mut browser, &mut other, "during-handler")?;
        println!("PASS: other page event during frozen handler in {elapsed:?}");
        client::health(port)?;
        let elapsed = pending.finish(504, BODY_TOTAL)?;
        println!(
            "PASS: frozen handler returned 504 in {elapsed:?}, within body_total={BODY_TOTAL:?}"
        );

        let elapsed = slow.finish(504, BODY_TOTAL)?;
        println!(
            "PASS: slow page event returned 504 in {elapsed:?}; detached event still holds its page lock"
        );
        let queued = Request::page_event(&browser, &slow_page, "queued-page", "noop")?;
        let elapsed = queued.finish(504, BODY_TOTAL)?;
        println!(
            "PASS: same-page request waiting behind the slow page lock returned 504 in {elapsed:?}"
        );
        let elapsed = client::event(&mut browser, &mut other, "during-page-lock")?;
        println!("PASS: other page event while detached page lock remained held in {elapsed:?}");

        let stalled = Request::start(&browser, &uploading, "partial.png", true)?;
        let elapsed = client::event(&mut browser, &mut other, "during-body")?;
        println!("PASS: other page event during partial body in {elapsed:?}");
        let elapsed = stalled.finish(408, BODY_TOTAL)?;
        println!(
            "PASS: incomplete body returned 408 in {elapsed:?}, body_idle={BODY_IDLE:?}, body_total={BODY_TOTAL:?}"
        );
        client::health(port)?;
        Ok(())
    })();
    // 阻塞池线程在解冻前无法退出，失败也必须先解冻，再回收应用进程。
    frozen.thaw()?;
    assertions?;

    process::until(
        || {
            Ok(std::fs::read(volume.dir().join("page-note.txt"))
                .is_ok_and(|bytes| bytes == b"slow-page-note"))
        },
        "detached page event finishing after thaw",
    )?;
    println!("PASS: detached page event finished its disk write after thaw");
    process::until(
        || absent(&orphan),
        "on_discard deleting the cancelled upload",
    )?;
    println!("PASS: on_discard removed the pre-existing cancel.png after thaw");
    let (recovered, _) = livecell::mount(&mut browser, "/")?;
    Request::start(&browser, &recovered, "recovered.png", false)?.finish(200, BODY_TOTAL)?;
    let saved = volume
        .dir()
        .join(format!("{}-recovered.png", recovered.token));
    ensure!(
        std::fs::read(saved)? == PAYLOAD,
        "recovered upload contents mismatch"
    );
    client::event(&mut browser, &mut other, "after-thaw")?;
    println!(
        "PASS: upload persisted after thaw without process restart; page events and healthz remained available"
    );
    Ok(())
}

fn absent(path: &Path) -> Result<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
    }
}
