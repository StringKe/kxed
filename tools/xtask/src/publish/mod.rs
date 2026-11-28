pub mod topology;

use crate::manifest_check::version::{active_stage_gate, ReleaseStage};
use crate::{package, support};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use topology::{verify_tag, PlannedCrate, PublishPlan};

pub const USAGE: &str =
    "publish (--alpha | --beta | --stable | --stage <stage>) [--dry-run] [--from-layer <0..=10>] [--only <crate>] [--tag <v0.0.x[-stage]>]";
const MAX_CRATE_ARCHIVE_BYTES: u64 = 10 * 1024 * 1024;
const INDEX_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const INDEX_POLL_INTERVAL: Duration = Duration::from_secs(3);

struct Options {
    stage: Option<ReleaseStage>,
    dry_run: bool,
    plan_only: bool,
    from_layer: usize,
    only: Option<String>,
    tag: Option<String>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        stage: None,
        dry_run: false,
        plan_only: false,
        from_layer: 0,
        only: None,
        tag: None,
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
            other => bail!("unknown publish option `{other}`; usage: cargo xtask {USAGE}"),
        }
    }
    Ok(options)
}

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

    publish_selected(&root, &selected, plan.stage)
}

fn env_git_tag() -> Option<String> {
    if std::env::var("GITHUB_REF_TYPE").ok().as_deref() == Some("tag") {
        std::env::var("GITHUB_REF_NAME").ok()
    } else {
        None
    }
}

fn print_plan(root: &Path, plan: &PublishPlan) {
    println!(
        "kxed publish plan: version = {} | stage = {} | prerelease = {} ({} crates across layers 0..=10)",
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

fn publish_selected(root: &Path, selected: &[&PlannedCrate], stage: ReleaseStage) -> Result<()> {
    let total = selected.len();
    for (index, item) in selected.iter().enumerate() {
        if crates_io_has_version(&item.name, &item.version)? {
            println!(
                "SKIP [{}/{total}] {}@{} (already published on crates.io)",
                index + 1,
                item.name,
                item.version
            );
            continue;
        }
        println!(
            "=== [{}/{total}] layer {} {}@{} (stage = {}) ===",
            index + 1,
            item.layer,
            item.name,
            item.version,
            stage.as_str()
        );
        let mut cmd = Command::new("cargo");
        if item.is_layer_zero {
            cmd.current_dir(&item.dir).args(["publish"]);
        } else {
            cmd.current_dir(root)
                .args(["publish", "--locked", "-p", &item.name]);
        }
        support::run(&mut cmd)?;
        wait_for_sparse_index(&item.name, &item.version)?;
    }
    println!(
        "PASS: published {total} crates in topological {} order (prerelease = {})",
        stage.as_str(),
        stage.is_prerelease()
    );
    Ok(())
}

fn sparse_index_url(name: &str) -> String {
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

fn crates_io_has_version(name: &str, version: &str) -> Result<bool> {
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
        "404" => Ok(false),
        "200" => {
            for line in body.lines().filter(|line| !line.trim().is_empty()) {
                let entry: serde_json::Value = serde_json::from_str(line)
                    .with_context(|| format!("invalid sparse index JSON line for {name}"))?;
                if entry["vers"].as_str() == Some(version) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        code => bail!("unexpected HTTP {code} from {url}"),
    }
}

fn wait_for_sparse_index(name: &str, version: &str) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::{parse, sparse_index_url};
    use crate::manifest_check::version::ReleaseStage;

    #[test]
    fn sparse_index_urls_follow_cargo_prefix_rules() {
        assert_eq!(
            sparse_index_url("kxed"),
            "https://index.crates.io/kx/ed/kxed"
        );
        assert_eq!(
            sparse_index_url("kxed-core"),
            "https://index.crates.io/kx/ed/kxed-core"
        );
    }

    #[test]
    fn options_parse_all_three_stages_and_reject_conflicts() {
        let to_args = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let alpha = parse(&to_args(&[
            "--alpha",
            "--dry-run",
            "--from-layer",
            "3",
            "--tag",
            "v0.0.1-alpha",
        ]))
        .unwrap();
        assert_eq!(alpha.stage, Some(ReleaseStage::Alpha));
        assert!(alpha.dry_run);
        assert_eq!(alpha.from_layer, 3);

        assert_eq!(
            parse(&to_args(&["--beta"])).unwrap().stage,
            Some(ReleaseStage::Beta)
        );
        assert_eq!(
            parse(&to_args(&["--stable"])).unwrap().stage,
            Some(ReleaseStage::Stable)
        );
        assert_eq!(
            parse(&to_args(&["--stage", "beta"])).unwrap().stage,
            Some(ReleaseStage::Beta)
        );
        assert!(parse(&to_args(&["--alpha", "--stable"])).is_err());
    }
}
