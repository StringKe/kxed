use crate::support;
use anyhow::{bail, Result};
use std::process::Command;

pub const USAGE: &str = "bench-compare <baseline.json> <current.json> [--tolerance <0.01..=0.50>]";

/// 判定逻辑只在 `kxed_bench::baseline` 一处；xtask 只校验参数并转给不启动负载的 `kxed-bench-compare`。
pub fn run(args: Vec<String>) -> Result<()> {
    let forwarded = forwarded(args)?;
    support::run(
        Command::new("cargo")
            .current_dir(support::workspace_root())
            .args([
                "run",
                "--locked",
                "--quiet",
                "-p",
                "kxed-bench",
                "--bin",
                "kxed-bench-compare",
                "--",
            ])
            .args(forwarded),
    )
}

fn forwarded(args: Vec<String>) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    let mut tolerance = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tolerance" => {
                let Some(value) = args.next() else {
                    bail!("--tolerance requires a value; usage: cargo xtask {USAGE}");
                };
                if tolerance.replace(value).is_some() {
                    bail!("--tolerance given more than once");
                }
            }
            flag if flag.starts_with("--") => {
                bail!("unknown option {flag}; usage: cargo xtask {USAGE}")
            }
            _ => paths.push(arg),
        }
    }
    if paths.len() != 2 {
        bail!("usage: cargo xtask {USAGE}");
    }
    paths.extend(tolerance);
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::forwarded;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn two_records_and_an_optional_tolerance_are_forwarded_in_order() {
        assert_eq!(
            forwarded(args(&["old.json", "new.json"])).unwrap(),
            ["old.json", "new.json"]
        );
        assert_eq!(
            forwarded(args(&["--tolerance", "0.2", "old.json", "new.json"])).unwrap(),
            ["old.json", "new.json", "0.2"]
        );
    }

    #[test]
    fn a_missing_record_or_an_unknown_option_is_rejected() {
        for values in [
            &["old.json"][..],
            &["old.json", "new.json", "third.json"][..],
            &["old.json", "new.json", "--tolerance"][..],
            &[
                "old.json",
                "new.json",
                "--tolerance",
                "0.1",
                "--tolerance",
                "0.2",
            ][..],
            &["old.json", "new.json", "--threshold", "0.1"][..],
        ] {
            assert!(forwarded(args(values)).is_err(), "{values:?}");
        }
    }
}
