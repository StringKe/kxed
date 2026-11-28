use crate::manifest_check::version::ReleaseStage;
use anyhow::{bail, ensure, Context, Result};
use std::path::PathBuf;

pub const USAGE: &str = "publish (--alpha | --beta | --stable | --stage <stage>) [--dry-run] [--from-layer <0..=10>] [--only <crate>] [--tag <v0.0.x[-stage]>] [--max-runtime-minutes <N>] [--max-new-crates <N>] [--start-after-epoch <unix_secs>] [--github-output <path>]";

pub(super) struct Options {
    pub(super) stage: Option<ReleaseStage>,
    pub(super) dry_run: bool,
    pub(super) plan_only: bool,
    pub(super) from_layer: usize,
    pub(super) only: Option<String>,
    pub(super) tag: Option<String>,
    pub(super) max_runtime_minutes: u64,
    pub(super) max_new_crates: Option<usize>,
    pub(super) start_after_epoch: u64,
    pub(super) github_output: Option<PathBuf>,
}

pub(super) fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        stage: None,
        dry_run: false,
        plan_only: false,
        from_layer: 0,
        only: None,
        tag: None,
        max_runtime_minutes: 0,
        max_new_crates: None,
        start_after_epoch: 0,
        github_output: None,
    };
    let mut set_stage = |target: ReleaseStage| -> Result<()> {
        if let Some(existing) = options.stage {
            ensure!(
                existing == target,
                "conflicting release stage flags (`{}` vs `{}`)",
                existing.as_str(),
                target.as_str()
            );
        }
        options.stage = Some(target);
        Ok(())
    };
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--alpha" => set_stage(ReleaseStage::Alpha)?,
            "--beta" => set_stage(ReleaseStage::Beta)?,
            "--stable" => set_stage(ReleaseStage::Stable)?,
            "--stage" => {
                let raw = iter
                    .next()
                    .with_context(|| format!("usage: cargo xtask {USAGE}"))?;
                set_stage(ReleaseStage::from_name(raw)?)?;
            }
            "--dry-run" => options.dry_run = true,
            "--plan" => options.plan_only = true,
            "--from-layer" => {
                let raw = iter
                    .next()
                    .with_context(|| format!("usage: cargo xtask {USAGE}"))?;
                options.from_layer = raw
                    .parse()
                    .with_context(|| format!("invalid --from-layer `{raw}`"))?;
            }
            "--only" => {
                options.only = Some(
                    iter.next()
                        .cloned()
                        .with_context(|| format!("usage: cargo xtask {USAGE}"))?,
                );
            }
            "--tag" => {
                options.tag = Some(
                    iter.next()
                        .cloned()
                        .with_context(|| format!("usage: cargo xtask {USAGE}"))?,
                );
            }
            "--max-runtime-minutes" => {
                let raw = iter
                    .next()
                    .with_context(|| format!("usage: cargo xtask {USAGE}"))?;
                options.max_runtime_minutes = raw
                    .parse()
                    .with_context(|| format!("invalid --max-runtime-minutes `{raw}`"))?;
            }
            "--max-new-crates" => {
                let raw = iter
                    .next()
                    .with_context(|| format!("usage: cargo xtask {USAGE}"))?;
                let parsed: usize = raw
                    .parse()
                    .with_context(|| format!("invalid --max-new-crates `{raw}`"))?;
                ensure!(parsed > 0, "--max-new-crates must be >= 1");
                options.max_new_crates = Some(parsed);
            }
            "--start-after-epoch" => {
                let raw = iter
                    .next()
                    .with_context(|| format!("usage: cargo xtask {USAGE}"))?;
                options.start_after_epoch = if raw.trim().is_empty() {
                    0
                } else {
                    raw.trim()
                        .parse()
                        .with_context(|| format!("invalid --start-after-epoch `{raw}`"))?
                };
            }
            "--github-output" => {
                options.github_output = Some(PathBuf::from(
                    iter.next()
                        .with_context(|| format!("usage: cargo xtask {USAGE}"))?,
                ));
            }
            other => bail!("unknown publish option `{other}`; usage: cargo xtask {USAGE}"),
        }
    }
    Ok(options)
}
