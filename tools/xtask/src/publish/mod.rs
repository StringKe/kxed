mod options;
mod rate_limit;
#[cfg(test)]
mod rate_limit_tests;
mod registry;
mod summary;
pub mod topology;

use crate::manifest_check::version::active_stage_gate;
use crate::{package, support};
use anyhow::{bail, ensure, Result};
pub use options::USAGE;
use options::{parse, Options};
use rate_limit::{
    compute_retry_wait, decide_after_rate_limit, start_after_wait, BatchAction, PacingState,
};
use registry::{
    publish_crate_once, query_crate_index_state, wait_for_sparse_index, CrateIndexState,
    PublishAttempt,
};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};
use summary::{emit_ci_outputs, finish_graceful_stop, BatchCounts, PublishSummary, StopDetail};
use topology::{verify_tag, PlannedCrate, PublishPlan};

const MAX_CRATE_ARCHIVE_BYTES: u64 = 10 * 1024 * 1024;

pub fn plan() -> Result<()> {
    let root = support::workspace_root();
    let plan = topology::load(&root)?;
    print_plan(&root, &plan);
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<()> {
    let options = parse(&args)?;
    if options.plan_only {
        return plan();
    }
    let Some(requested_stage) = options.stage else {
        bail!(
            "explicit release stage flag is required (`--alpha`, `--beta`, `--stable`, or `--stage <stage>`); usage: cargo xtask {USAGE}"
        );
    };
    let allowed_stage = active_stage_gate()?;
    ensure!(
        requested_stage == allowed_stage,
        "Release Stage Gate is locked to `{}`: refusing `{}` publish",
        allowed_stage.as_str(),
        requested_stage.as_str()
    );
    let root = support::workspace_root();
    let plan = topology::load_with_gate(&root, allowed_stage)?;
    ensure!(
        plan.stage == requested_stage,
        "Cargo.toml stage `{}` does not match requested `--{}`",
        plan.stage.as_str(),
        requested_stage.as_str()
    );
    if let Some(tag) = options.tag.clone().or_else(env_git_tag) {
        verify_tag(&tag, &plan.version, allowed_stage)?;
    }

    let selected: Vec<&PlannedCrate> = plan
        .crates
        .iter()
        .filter(|item| match &options.only {
            Some(name) => item.name == *name,
            None => item.layer >= options.from_layer,
        })
        .collect();
    ensure!(
        !selected.is_empty(),
        "no crates matched the selection (--from-layer {} {:?})",
        options.from_layer,
        options.only
    );

    if options.dry_run {
        print_plan(&root, &plan);
        package::package_and_check_sizes(&root, MAX_CRATE_ARCHIVE_BYTES)?;
        println!(
            "PASS: {} dry-run (prerelease = {}) packaged all {} crates for {} within the 10 MiB crates.io limit",
            plan.stage.as_str(),
            plan.prerelease,
            plan.crates.len(),
            plan.version
        );
        return Ok(());
    }

    publish_selected(&root, &plan, &selected, &options)
}

fn env_git_tag() -> Option<String> {
    if std::env::var("GITHUB_REF_TYPE").ok().as_deref() == Some("tag") {
        std::env::var("GITHUB_REF_NAME").ok()
    } else {
        None
    }
}

fn print_plan(root: &Path, plan: &PublishPlan) {
    let max_layer = plan.crates.iter().map(|c| c.layer).max().unwrap_or(0);
    println!(
        "kxed publish plan: version = {} | stage = {} | prerelease = {} ({} crates across layers 0..={max_layer})",
        plan.version,
        plan.stage.as_str(),
        plan.prerelease,
        plan.crates.len()
    );
    for item in &plan.crates {
        let rel = item.dir.strip_prefix(root).unwrap_or(&item.dir);
        println!(
            "  [layer {:>2}] {:<28} {} ({})",
            item.layer,
            item.name,
            item.version,
            rel.display()
        );
    }
}

fn publish_selected(
    root: &Path,
    plan: &PublishPlan,
    selected: &[&PlannedCrate],
    options: &Options,
) -> Result<()> {
    let total = selected.len();
    let started = Instant::now();
    let max_runtime = (options.max_runtime_minutes > 0)
        .then(|| Duration::from_secs(options.max_runtime_minutes * 60));
    let mut published_count = 0usize;
    let mut skipped_count = 0usize;
    let mut pacing = PacingState::default();

    if let Some(initial_wait) = start_after_wait(options.start_after_epoch, SystemTime::now()) {
        match decide_after_rate_limit(started.elapsed(), max_runtime, &initial_wait) {
            BatchAction::WaitAndRetry { wait, retry_after } => {
                println!(
                    "WAIT: honoring --start-after-epoch; sleeping {}s until {}",
                    wait.as_secs(),
                    retry_after
                );
                std::thread::sleep(wait);
            }
            BatchAction::StopGracefully {
                reason,
                retry_after,
                retry_epoch,
            } => {
                return finish_graceful_stop(
                    plan,
                    selected,
                    BatchCounts {
                        published: 0,
                        skipped: 0,
                    },
                    StopDetail {
                        reason,
                        retry_after,
                        retry_epoch,
                    },
                    options,
                );
            }
        }
    }

    for (index, item) in selected.iter().enumerate() {
        loop {
            let is_new = match query_crate_index_state(&item.name, &item.version)? {
                CrateIndexState::PublishedTargetVersion => {
                    skipped_count += 1;
                    println!(
                        "SKIP [{}/{total}] {}@{} (already published on crates.io)",
                        index + 1,
                        item.name,
                        item.version
                    );
                    break;
                }
                CrateIndexState::NotFound => true,
                CrateIndexState::ExistingOtherVersion => false,
            };
            if let Some(limit) = options.max_new_crates {
                if published_count >= limit {
                    return finish_graceful_stop(
                        plan,
                        &selected[index..],
                        BatchCounts {
                            published: published_count,
                            skipped: skipped_count,
                        },
                        StopDetail {
                            reason: format!("reached --max-new-crates limit ({limit})"),
                            retry_after: None,
                            retry_epoch: None,
                        },
                        options,
                    );
                }
            }
            if let Some(pace) = pacing.pacing_wait(is_new, SystemTime::now()) {
                match decide_after_rate_limit(started.elapsed(), max_runtime, &pace) {
                    BatchAction::WaitAndRetry { wait, retry_after } => {
                        println!(
                            "PACE: waiting {}s before {}@{} ({})",
                            wait.as_secs(),
                            item.name,
                            item.version,
                            retry_after
                        );
                        std::thread::sleep(wait);
                    }
                    BatchAction::StopGracefully {
                        reason,
                        retry_after,
                        retry_epoch,
                    } => {
                        return finish_graceful_stop(
                            plan,
                            &selected[index..],
                            BatchCounts {
                                published: published_count,
                                skipped: skipped_count,
                            },
                            StopDetail {
                                reason,
                                retry_after,
                                retry_epoch,
                            },
                            options,
                        );
                    }
                }
            }
            println!(
                "=== [{}/{total}] layer {} {}@{} (stage = {}, new_crate = {is_new}) ===",
                index + 1,
                item.layer,
                item.name,
                item.version,
                plan.stage.as_str()
            );
            match publish_crate_once(root, item)? {
                PublishAttempt::Published => {
                    wait_for_sparse_index(&item.name, &item.version)?;
                    published_count += 1;
                    pacing.record_success(is_new, SystemTime::now());
                    break;
                }
                PublishAttempt::AlreadyUploaded => {
                    wait_for_sparse_index(&item.name, &item.version)?;
                    skipped_count += 1;
                    break;
                }
                PublishAttempt::RateLimited(output) => {
                    pacing.record_rate_limit(is_new);
                    let retry = compute_retry_wait(&output, SystemTime::now());
                    match decide_after_rate_limit(started.elapsed(), max_runtime, &retry) {
                        BatchAction::WaitAndRetry { wait, retry_after } => {
                            println!(
                                "WAIT: crates.io rate limit on {}@{}; sleeping {}s until {} before retry",
                                item.name,
                                item.version,
                                wait.as_secs(),
                                retry_after
                            );
                            std::thread::sleep(wait);
                        }
                        BatchAction::StopGracefully {
                            reason,
                            retry_after,
                            retry_epoch,
                        } => {
                            return finish_graceful_stop(
                                plan,
                                &selected[index..],
                                BatchCounts {
                                    published: published_count,
                                    skipped: skipped_count,
                                },
                                StopDetail {
                                    reason,
                                    retry_after,
                                    retry_epoch,
                                },
                                options,
                            );
                        }
                    }
                }
                PublishAttempt::Failed(message) => bail!("{message}"),
            }
        }
    }

    let summary = PublishSummary {
        version: plan.version.clone(),
        stage: plan.stage.as_str().to_owned(),
        all_published: true,
        published_count,
        skipped_count,
        remaining: Vec::new(),
        stop_reason: None,
        next_retry_after: None,
        next_retry_epoch: None,
    };
    emit_ci_outputs(options, &summary)?;
    println!(
        "PASS: all {total} crates published for {} (newly published = {published_count}, skipped = {skipped_count}, prerelease = {})",
        plan.version,
        plan.stage.is_prerelease()
    );
    Ok(())
}
