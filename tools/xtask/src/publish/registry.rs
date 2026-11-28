use super::rate_limit::{is_already_uploaded, is_rate_limited};
use super::topology::PlannedCrate;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const INDEX_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const INDEX_POLL_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrateIndexState {
    NotFound,
    ExistingOtherVersion,
    PublishedTargetVersion,
}

pub enum PublishAttempt {
    Published,
    AlreadyUploaded,
    RateLimited(String),
    Failed(String),
}

pub fn publish_crate_once(root: &Path, item: &PlannedCrate) -> Result<PublishAttempt> {
    let mut cmd = Command::new("cargo");
    if item.is_layer_zero {
        cmd.current_dir(&item.dir).args(["publish"]);
    } else {
        cmd.current_dir(root)
            .args(["publish", "--locked", "-p", &item.name]);
    }
    let output = cmd
        .output()
        .with_context(|| format!("failed to invoke cargo publish for {}", item.name))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.is_empty() {
        print!("{stdout}");
    }
    if !stderr.is_empty() {
        eprint!("{stderr}");
    }
    if output.status.success() {
        return Ok(PublishAttempt::Published);
    }
    let combined = format!("{stdout}\n{stderr}");
    if is_rate_limited(&combined) {
        return Ok(PublishAttempt::RateLimited(combined));
    }
    if is_already_uploaded(&combined) {
        return Ok(PublishAttempt::AlreadyUploaded);
    }
    Ok(PublishAttempt::Failed(format!(
        "cargo publish for {}@{} exited with {}",
        item.name, item.version, output.status
    )))
}

pub fn sparse_index_url(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.len() {
        1 => format!("https://index.crates.io/1/{lower}"),
        2 => format!("https://index.crates.io/2/{lower}"),
        3 => format!("https://index.crates.io/3/{}/{lower}", &lower[..1]),
        _ => format!(
            "https://index.crates.io/{}/{}/{lower}",
            &lower[..2],
            &lower[2..4]
        ),
    }
}

pub fn query_crate_index_state(name: &str, version: &str) -> Result<CrateIndexState> {
    let url = sparse_index_url(name);
    let output = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "15",
            "--write-out",
            "\n%{http_code}",
            &url,
        ])
        .output()
        .context("failed to invoke curl against index.crates.io")?;
    if !output.status.success() {
        bail!(
            "curl against {url} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, status) = text.rsplit_once('\n').unwrap_or(("", text.trim()));
    match status.trim() {
        "404" => Ok(CrateIndexState::NotFound),
        "200" => {
            for line in body.lines().filter(|line| !line.trim().is_empty()) {
                let entry: serde_json::Value = serde_json::from_str(line)
                    .with_context(|| format!("invalid sparse index JSON line for {name}"))?;
                if entry["vers"].as_str() == Some(version) {
                    return Ok(CrateIndexState::PublishedTargetVersion);
                }
            }
            Ok(CrateIndexState::ExistingOtherVersion)
        }
        code => bail!("unexpected HTTP {code} from {url}"),
    }
}

pub fn crates_io_has_version(name: &str, version: &str) -> Result<bool> {
    Ok(matches!(
        query_crate_index_state(name, version)?,
        CrateIndexState::PublishedTargetVersion
    ))
}

pub fn wait_for_sparse_index(name: &str, version: &str) -> Result<()> {
    let started = Instant::now();
    while started.elapsed() < INDEX_WAIT_TIMEOUT {
        if crates_io_has_version(name, version)? {
            return Ok(());
        }
        std::thread::sleep(INDEX_POLL_INTERVAL);
    }
    bail!(
        "timed out after {}s waiting for {name}@{version} to appear in index.crates.io",
        INDEX_WAIT_TIMEOUT.as_secs()
    )
}
