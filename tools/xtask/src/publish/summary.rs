use super::options::Options;
use super::registry::crates_io_has_version;
use super::topology::{PlannedCrate, PublishPlan};
use anyhow::{Context, Result};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishSummary {
    pub version: String,
    pub stage: String,
    pub all_published: bool,
    pub published_count: usize,
    pub skipped_count: usize,
    pub remaining: Vec<String>,
    pub stop_reason: Option<String>,
    pub next_retry_after: Option<String>,
    pub next_retry_epoch: Option<u64>,
}

pub(super) struct BatchCounts {
    pub(super) published: usize,
    pub(super) skipped: usize,
}

pub(super) struct StopDetail {
    pub(super) reason: String,
    pub(super) retry_after: Option<String>,
    pub(super) retry_epoch: Option<u64>,
}

pub(super) fn finish_graceful_stop(
    plan: &PublishPlan,
    tail: &[&PlannedCrate],
    counts: BatchCounts,
    stop: StopDetail,
    options: &Options,
) -> Result<()> {
    let mut remaining = Vec::new();
    for item in tail {
        if !crates_io_has_version(&item.name, &item.version)? {
            remaining.push(format!("{}@{}", item.name, item.version));
        }
    }
    let all_published = remaining.is_empty();
    let summary = PublishSummary {
        version: plan.version.clone(),
        stage: plan.stage.as_str().to_owned(),
        all_published,
        published_count: counts.published,
        skipped_count: counts.skipped,
        remaining,
        stop_reason: Some(stop.reason.clone()),
        next_retry_after: stop.retry_after.clone(),
        next_retry_epoch: stop.retry_epoch,
    };
    emit_ci_outputs(options, &summary)?;
    println!(
        "PAUSE: exiting cleanly ({}); newly published = {}, skipped = {}, remaining = {}",
        stop.reason,
        counts.published,
        counts.skipped,
        summary.remaining.len()
    );
    if let Some(retry) = &stop.retry_after {
        println!("NEXT RETRY AFTER: {retry}");
    }
    for name in &summary.remaining {
        println!("  remaining: {name}");
    }
    Ok(())
}

pub(super) fn emit_ci_outputs(options: &Options, summary: &PublishSummary) -> Result<()> {
    let output_path = options
        .github_output
        .clone()
        .or_else(|| std::env::var_os("GITHUB_OUTPUT").map(PathBuf::from));
    if let Some(path) = output_path {
        write_github_output(&path, summary)?;
    }
    if let Some(summary_path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        write_github_summary(Path::new(&summary_path), summary)?;
    }
    Ok(())
}

pub fn write_github_output(path: &Path, summary: &PublishSummary) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening GITHUB_OUTPUT {}", path.display()))?;
    writeln!(file, "all_published={}", summary.all_published)?;
    writeln!(file, "published_count={}", summary.published_count)?;
    writeln!(file, "skipped_count={}", summary.skipped_count)?;
    writeln!(file, "remaining_count={}", summary.remaining.len())?;
    writeln!(
        file,
        "next_retry_after={}",
        summary.next_retry_after.as_deref().unwrap_or("")
    )?;
    let epoch_str = summary
        .next_retry_epoch
        .map(|v| v.to_string())
        .unwrap_or_default();
    writeln!(file, "next_retry_epoch={epoch_str}")?;
    Ok(())
}

pub fn write_github_summary(path: &Path, summary: &PublishSummary) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening GITHUB_STEP_SUMMARY {}", path.display()))?;
    writeln!(
        file,
        "### crates.io Publish Summary (`{}` / `{}`)\n",
        summary.version, summary.stage
    )?;
    writeln!(file, "| Metric | Value |")?;
    writeln!(file, "| --- | --- |")?;
    writeln!(file, "| All published | `{}` |", summary.all_published)?;
    writeln!(file, "| Newly published | `{}` |", summary.published_count)?;
    writeln!(file, "| Skipped | `{}` |", summary.skipped_count)?;
    writeln!(file, "| Remaining | `{}` |", summary.remaining.len())?;
    if let Some(retry) = &summary.next_retry_after {
        writeln!(file, "| Next retry window | `{retry}` |")?;
    }
    if let Some(reason) = &summary.stop_reason {
        writeln!(file, "\nBatch stopped cleanly: {reason}")?;
    }
    if !summary.remaining.is_empty() {
        writeln!(file, "\nRemaining crates:")?;
        for name in &summary.remaining {
            writeln!(file, "- `{name}`")?;
        }
    }
    Ok(())
}
