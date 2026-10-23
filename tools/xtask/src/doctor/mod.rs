//! 本地前置条件检查：gate、release、fuzz 与真实库轮次各自要的工具，以及 smoke 的固定端口。
//! gate 与 release 在第一步之前用同一个检查，只核对计划内步骤要用的工具，缺什么一次报全。

mod ports;

use anyhow::{bail, Result};
use ports::busy_smoke_ports;
use std::process::{Command, Stdio};

pub const USAGE: &str = "doctor [--for gate|release|fuzz|services]...";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    Gate,
    Release,
    Fuzz,
    Services,
}

impl Purpose {
    const ALL: [Self; 4] = [Self::Gate, Self::Release, Self::Fuzz, Self::Services];

    fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "gate" => Self::Gate,
            "release" => Self::Release,
            "fuzz" => Self::Fuzz,
            "services" => Self::Services,
            other => bail!("--for accepts gate, release, fuzz or services, not {other}"),
        })
    }
}

pub struct Tool {
    pub name: &'static str,
    /// 任一候选命令成功即算具备；Chrome 在各平台的可执行名不同。
    candidates: &'static [&'static [&'static str]],
    purposes: &'static [Purpose],
    /// 为空表示该用途的每一步都要；否则只有计划包含这些步骤时才检查。
    steps: &'static [&'static str],
    install: &'static str,
}

const fn tool(
    name: &'static str,
    candidates: &'static [&'static [&'static str]],
    purposes: &'static [Purpose],
    steps: &'static [&'static str],
    install: &'static str,
) -> Tool {
    Tool {
        name,
        candidates,
        purposes,
        steps,
        install,
    }
}

use Purpose::{Fuzz, Gate, Release, Services};

const BROWSER_STEPS: &[&str] = &[
    "browser-check",
    "browser-test",
    "browser-bundle",
    "browser-regression",
];
const CHROME: &[&[&str]] = &[
    &[
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "--version",
    ],
    &["google-chrome", "--version"],
    &["chromium", "--version"],
];
/// `KXED_BROWSER_CHROME` 指定的可执行文件优先于这里的候选。
const CHROME_OVERRIDE: &str = "KXED_BROWSER_CHROME";

pub const TOOLS: &[Tool] = &[
    tool(
        "rustup",
        &[&["rustup", "--version"]],
        &[Gate, Release, Fuzz, Services],
        &[],
        "see https://rustup.rs",
    ),
    tool(
        "cargo-nextest",
        &[&["cargo", "nextest", "--version"]],
        &[Gate, Services],
        &["test-build", "test"],
        "cargo install --locked cargo-nextest",
    ),
    tool(
        "cargo-audit",
        &[&["cargo", "audit", "--version"]],
        &[Gate],
        &["advisory"],
        "cargo install --locked cargo-audit",
    ),
    tool(
        "cargo-deny",
        &[&["cargo", "deny", "--version"]],
        &[Release],
        &["license"],
        "cargo install --locked cargo-deny",
    ),
    tool(
        "cargo-fuzz",
        &[&["cargo", "fuzz", "--version"]],
        &[Fuzz],
        &[],
        "cargo install cargo-fuzz --version 0.13.2 --locked",
    ),
    tool(
        "fuzz nightly",
        &[&["rustup", "run", "nightly-2026-10-01", "rustc", "--version"]],
        &[Gate],
        &["fuzz-check"],
        "rustup toolchain install nightly-2026-10-01 --profile minimal",
    ),
    tool(
        "vp",
        &[&["vp", "--version"]],
        &[Gate],
        BROWSER_STEPS,
        "curl -fsSL https://vite.plus | bash",
    ),
    tool(
        "Chrome",
        CHROME,
        &[Gate],
        // `test` 跑 fly-tenant 用 `LiveBrowser` 的浏览器用例，没有 Chrome 时它 panic。
        &["test", "browser-test", "browser-regression"],
        "install Google Chrome or set KXED_BROWSER_CHROME",
    ),
    tool(
        "docker",
        &[&["docker", "version", "--format", "{{.Server.Version}}"]],
        &[Release, Services],
        &["compose", "deploy-static", "deploy-template"],
        "install Docker Desktop or OrbStack and start it",
    ),
    tool(
        "kubectl",
        &[&["kubectl", "version", "--client"]],
        &[Release],
        &["deploy-static"],
        "install kubectl",
    ),
    tool(
        "openssl",
        &[&["openssl", "version"]],
        &[Release],
        &["compose", "deploy-static"],
        "install OpenSSL",
    ),
];

pub fn run(args: Vec<String>) -> Result<()> {
    let mut purposes = Vec::new();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--for", Some(value)) => purposes.push(Purpose::parse(&value)?),
            _ => bail!("usage: cargo xtask {USAGE}"),
        }
    }
    if purposes.is_empty() {
        purposes = Purpose::ALL.to_vec();
    }
    let mut failures = missing_tools(
        TOOLS
            .iter()
            .filter(|tool| purposes.iter().any(|purpose| needed(tool, *purpose, None))),
    );
    if purposes.contains(&Purpose::Gate) {
        failures.extend(busy_smoke_ports()?);
    }
    finish(failures)
}

/// gate 与 release 的入口检查：`plan` 是计划内的步骤名（含并发组的子步骤）。
pub fn check(purpose: Purpose, plan: &[&str], smoke_ports: bool) -> Result<()> {
    let mut failures = missing_tools(
        TOOLS
            .iter()
            .filter(|tool| needed(tool, purpose, Some(plan))),
    );
    if smoke_ports {
        failures.extend(busy_smoke_ports()?);
    }
    finish(failures)
}

fn finish(failures: Vec<String>) -> Result<()> {
    if failures.is_empty() {
        println!("doctor: every required tool is installed and the smoke ports are free");
        return Ok(());
    }
    for failure in &failures {
        eprintln!("FAIL {failure}");
    }
    bail!(
        "{} prerequisite(s) missing; see the lines above",
        failures.len()
    )
}

pub(crate) fn needed(tool: &Tool, purpose: Purpose, plan: Option<&[&str]>) -> bool {
    tool.purposes.contains(&purpose)
        && match plan {
            Some(plan) if !tool.steps.is_empty() => {
                tool.steps.iter().any(|step| plan.contains(step))
            }
            _ => true,
        }
}

fn missing_tools<'a>(tools: impl Iterator<Item = &'a Tool>) -> Vec<String> {
    tools
        .filter_map(|tool| {
            let chrome = std::env::var(CHROME_OVERRIDE)
                .ok()
                .filter(|_| tool.name == "Chrome");
            let found = match &chrome {
                Some(path) => probe(&[&[path.as_str(), "--version"]]),
                None => probe(tool.candidates),
            };
            match found {
                Some(version) => {
                    println!("PASS {} {version}", tool.name);
                    None
                }
                None => Some(format!(
                    "{} is missing; install with `{}`",
                    tool.name, tool.install
                )),
            }
        })
        .collect()
}

pub(crate) fn probe(candidates: &[&[&str]]) -> Option<String> {
    candidates.iter().find_map(|candidate| {
        let (program, args) = candidate.split_first()?;
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        output.status.success().then(|| {
            let text = String::from_utf8_lossy(&output.stdout);
            text.lines().next().unwrap_or_default().trim().to_owned()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{needed, probe, Purpose, TOOLS};

    fn tool(name: &str) -> &'static super::Tool {
        TOOLS.iter().find(|tool| tool.name == name).unwrap()
    }

    #[test]
    fn a_missing_program_is_reported_and_a_present_one_returns_its_version() {
        assert_eq!(
            probe(&[&["kxed-tool-that-does-not-exist", "--version"]]),
            None
        );
        assert_eq!(probe(&[&["sh", "-c", "exit 3"]]), None);
        let version = probe(&[
            &["kxed-tool-that-does-not-exist"],
            &["sh", "-c", "echo tool 1.2.3"],
        ]);
        assert_eq!(version.as_deref(), Some("tool 1.2.3"));
    }

    /// `gate --only msrv` 不应因为没装 Chrome 或 vp 而失败。
    #[test]
    fn the_gate_checks_only_tools_its_planned_steps_use() {
        let msrv: &[&str] = &["msrv"];
        assert!(needed(tool("rustup"), Purpose::Gate, Some(msrv)));
        for name in ["vp", "Chrome", "cargo-audit", "cargo-nextest"] {
            assert!(!needed(tool(name), Purpose::Gate, Some(msrv)), "{name}");
        }
        assert!(needed(
            tool("Chrome"),
            Purpose::Gate,
            Some(&["browser-test"])
        ));
        let test: &[&str] = &["test"];
        assert!(needed(tool("Chrome"), Purpose::Gate, Some(test)));
        assert!(!needed(tool("vp"), Purpose::Gate, Some(test)));
        assert!(!needed(
            tool("Chrome"),
            Purpose::Gate,
            Some(&["test-build"])
        ));
        assert!(needed(tool("cargo-audit"), Purpose::Gate, None));
        assert!(!needed(tool("cargo-deny"), Purpose::Gate, None));
        assert!(needed(
            tool("cargo-deny"),
            Purpose::Release,
            Some(&["license"])
        ));
        assert!(needed(tool("cargo-fuzz"), Purpose::Fuzz, None));
        assert!(needed(tool("docker"), Purpose::Services, None));
        let nightly = tool("fuzz nightly");
        assert!(needed(nightly, Purpose::Gate, Some(&["fuzz-check"])));
        assert!(!needed(nightly, Purpose::Gate, Some(msrv)));
    }

    /// 探测与安装提示里的日期要跟 `fuzz/rust-toolchain.toml` 一起改，否则 gate 预检查的是另一个 nightly。
    #[test]
    fn the_fuzz_toolchain_probe_names_the_pinned_nightly() {
        let root = crate::support::workspace_root();
        let channel = crate::support::toolchain::parse_channel(
            &std::fs::read_to_string(root.join("fuzz/rust-toolchain.toml")).unwrap(),
            "fuzz/rust-toolchain.toml",
        )
        .unwrap();
        let nightly = tool("fuzz nightly");
        assert_eq!(nightly.candidates[0][2], channel);
        assert!(nightly.install.contains(&channel), "{}", nightly.install);
    }
}
