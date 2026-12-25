//! 真实的基线二进制写下裸 subject 的通知：基线是最后一个 `Recipient::user` 存裸 subject 的提交，补丁只给基线 full-backend 加上与 HEAD 同路径的通知路由。
//! 整批换成 HEAD 与逐台滚动到 guard 之后的提交各跑一遍，两条路径都核对站内信与 outbox 一条不丢、一条不重。

mod batch;
mod rolling;
mod support;

use super::super::{cluster, image};
use crate::rooms_cluster::{client::Client, session_key};
use crate::support::{self as xtask_support, evidence::Evidence, jwt::Signer};
use anyhow::{Context, Result, bail};
use cluster::Cluster;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

/// 每个基线：检出的提交、给它补通知路由的补丁、补丁之后的 image 名。
struct Overlay {
    name: &'static str,
    revision: &'static str,
    patch: &'static str,
}

/// 4c04a53dd 是 `Recipient::user` 还存裸 subject 的最后一个提交（HELLO 15）。
const BARE: Overlay = Overlay {
    name: "bare",
    revision: "4c04a53dd90bf497bf22cd8cb14b7f1eaca5416f",
    patch: include_str!("../../../../assets/notify-legacy-app/bare.patch"),
};
/// b1d88d000 引入 `identity` 种类与 `notify recipient update`，HELLO 仍是 15，与 BARE 之间有真实的逐台滚动窗口。
const GUARD: Overlay = Overlay {
    name: "guard",
    revision: "b1d88d000cb244979bd2739f78aa617b2d71442f",
    patch: include_str!("../../../../assets/notify-legacy-app/guard.patch"),
};

impl Overlay {
    fn identity(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(self.revision.as_bytes());
        hash.update([0]);
        hash.update(self.patch.as_bytes());
        const_hex::encode(hash.finalize())
    }

    fn built(&self) -> bool {
        image::labelled(&self.identity())
    }
}

pub const BUILD_COMMAND: &str = "cargo xtask upgrade-mix build-notify";

/// 两个补丁后的基线 image；HEAD 的 image 由 `upgrade-mix build HEAD` 提供。
pub fn build() -> Result<()> {
    for overlay in [&BARE, &GUARD] {
        if overlay.built() {
            println!("notify {} image already built", overlay.name);
            continue;
        }
        let identity = overlay.identity();
        image::in_checkout(overlay.revision, |source| {
            let patch = source
                .parent()
                .context("checkout has no parent")?
                .join("overlay.patch");
            std::fs::write(&patch, overlay.patch)?;
            apply(source, &patch)?;
            image::docker_build_fresh(&identity, source)
        })?;
    }
    Ok(())
}

fn apply(source: &Path, patch: &Path) -> Result<()> {
    xtask_support::run(
        Command::new("git")
            .current_dir(source)
            .arg("apply")
            .arg(patch),
    )
}

fn scenario(run: impl FnOnce(&mut Cluster, &Client, &Signer) -> Result<()>) -> Result<()> {
    let (signer, jwt) = Signer::random()?;
    let secrets = [jwt, session_key()?, xtask_support::random_hex(32)?];
    let secrets = cluster::SECRETS.into_iter().zip(secrets).collect();
    let mut cluster = Cluster::create(secrets, cluster::full_backend_env())?;
    let client = Client::new(&signer.operator()?);
    let result = run(&mut cluster, &client, &signer);
    if result.is_err() {
        cluster.print_logs();
    }
    cluster.remove();
    result
}

/// 缺 image 时给出补齐命令而不是失败，与其余混跑步骤同口径。
pub fn evidence() -> Result<Evidence> {
    let head = image::resolve("HEAD")?;
    if !(BARE.built() && GUARD.built() && image::labelled(&head)) {
        return Ok(Evidence::Unknown(format!(
            "historical notify images are missing; run {BUILD_COMMAND} and cargo xtask upgrade-mix build {}",
            image::short(&head)
        )));
    }
    run_scenarios(&head, true, true)?;
    Ok(Evidence::Pass)
}

pub fn run(only: Option<&str>) -> Result<()> {
    let head = image::resolve("HEAD")?;
    let head_needed = only != Some("rolling");
    if !(BARE.built() && GUARD.built() && (!head_needed || image::labelled(&head))) {
        bail!(
            "images are missing; run {BUILD_COMMAND} and cargo xtask upgrade-mix build {}",
            image::short(&head)
        );
    }
    match only {
        None => run_scenarios(&head, true, true),
        Some("batch") => run_scenarios(&head, true, false),
        Some("rolling") => run_scenarios(&head, false, true),
        Some(other) => bail!("notify-history runs batch or rolling, not {other}"),
    }
}

fn run_scenarios(head: &str, batch: bool, rolling: bool) -> Result<()> {
    let bare = image::tag(&BARE.identity());
    let guard = image::tag(&GUARD.identity());
    let head = image::tag(head);
    println!(
        "upgrade-mix notify history: bare {bare} -> HEAD {head} (one batch), bare {bare} -> guard {guard} (rolling)"
    );
    if rolling {
        scenario(|cluster, client, _| rolling::run(cluster, client, &bare, &guard))?;
    }
    if batch {
        scenario(|cluster, client, signer| batch::run(cluster, client, signer, &bare, &head))?;
    }
    Ok(())
}
