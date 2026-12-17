//! 推送前快速检查与 GitHub Actions `CI Fast` 的唯一定义：覆盖 Fast Gates 与全/默认/单后端特性 lint，不含全量测试。

#[cfg(test)]
mod tests;

use crate::doctor::{self, Purpose};
use crate::gate::steps::{self, Step};
use crate::gate::{names, preflight, run_steps};
use anyhow::{bail, Result};

pub const USAGE: &str = "ci-fast [--group gates|lint] [--from <step>] [--only <step>] [--list]";

pub(crate) fn gates() -> Vec<Step> {
    vec![
        steps::fmt_step(),
        steps::xtask_test_step(),
        steps::code_shape_step(),
        steps::manifest_check_step(),
        steps::docs_check_step(),
        steps::procedure_integration_step(),
    ]
}

pub(crate) fn lint() -> Vec<Step> {
    vec![
        steps::clippy_step(),
        steps::clippy_default_step(),
        steps::clippy_backends_step(),
    ]
}

pub(crate) fn all() -> Vec<Step> {
    let mut steps = gates();
    steps.extend(lint());
    steps
}

pub(crate) fn select_group(args: Vec<String>) -> Result<(Vec<Step>, Vec<String>)> {
    let mut group: Option<String> = None;
    let mut rest = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--group" {
            let value = iter
                .next()
                .ok_or_else(|| anyhow::anyhow!("--group requires gates or lint"))?;
            if group.is_some() {
                bail!("--group may only be specified once");
            }
            group = Some(value);
        } else {
            rest.push(arg);
        }
    }
    let steps = match group.as_deref() {
        None => all(),
        Some("gates") => gates(),
        Some("lint") => lint(),
        Some(other) => bail!("--group accepts gates or lint, not {other}"),
    };
    Ok((steps, rest))
}

pub fn run(args: Vec<String>) -> Result<()> {
    let (steps, rest) = select_group(args)?;
    run_steps("ci-fast", steps, rest, |plan| {
        preflight::scrub_git_repo_env();
        preflight::scrub_test_services();
        doctor::check(Purpose::Gate, &names(plan), false)
    })
}
