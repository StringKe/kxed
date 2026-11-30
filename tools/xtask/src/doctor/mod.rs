//! 本地前置条件检查：gate、release、fuzz、真实库轮次与 Cloudflare 部署各自要的工具，以及 smoke 的固定端口；gate 与 release 在第一步之前用同一个检查，只核对计划内步骤要用的工具，缺什么一次报全。

mod ports;

use anyhow::{bail, Result};
use ports::busy_smoke_ports;
use std::process::{Command, Stdio};

pub const USAGE: &str = "doctor [--for gate|release|fuzz|services|cloudflare]...";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    Gate,
    Release,
    Fuzz,
    Services,
    Cloudflare,
}

impl Purpose {
    const ALL: [Self; 5] = [
        Self::Gate,
        Self::Release,
        Self::Fuzz,
        Self::Services,
        Self::Cloudflare,
    ];

    fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "gate" => Self::Gate,
            "release" => Self::Release,
            "fuzz" => Self::Fuzz,
            "services" => Self::Services,
            "cloudflare" => Self::Cloudflare,
            other => {
                bail!("--for accepts gate, release, fuzz, services or cloudflare, not {other}")
            }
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

use Purpose::{Cloudflare, Fuzz, Gate, Release, Services};

const VP_STEPS: &[&str] = &[
    "browser-check",
    "browser-test",
    "browser-bundle",
    "vite-plugin-check",
    "rpc-targets",
    "vite-integration",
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
        &[Gate, Release],
        &["desktop-check", "license"],
        "cargo install --locked cargo-deny",
    ),
    tool(
        "cargo-xwin",
        &[&["cargo", "xwin", "--version"]],
        &[Gate],
        &["windows-check"],
        "cargo install --locked cargo-xwin",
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
        VP_STEPS,
        "curl -fsSL https://vite.plus | bash",
    ),
    tool(
        "npx",
        &[&["npx", "--version"]],
        &[Gate, Cloudflare],
        &["rpc-targets", "cloudflare-deploy"],
        "install Node.js 22.12 or newer (the one vp manages includes npx); rpc-targets runs a pinned @redocly/cli through npx",
    ),
    tool(
        "JDK",
        &[&["javac", "--version"]],
        &[Gate],
        &["rpc-targets"],
        "install a JDK 21 or newer (javac and java on PATH)",
    ),
    tool(
        "curl",
        &[&["curl", "--version"]],
        &[Gate],
        &["rpc-targets"],
        "install curl; rpc-targets fetches the client libraries from Maven Central",
    ),
    tool(
        "PHP",
        &[&["php", "--version"]],
        &[Gate],
        &["rpc-targets"],
        "install PHP 8.2 or newer with the curl and json extensions",
    ),
    tool(
        "Composer",
        &[&["composer", "--version"]],
        &[Gate],
        &["rpc-targets"],
        "install Composer 2; rpc-targets installs the PHP sample's locked dependencies from Packagist",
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
        &[Release, Services, Cloudflare],
        &[
            "compose",
            "deploy-static",
            "deploy-template",
            "k8s-runtime",
            "cloudflare-deploy",
        ],
        "install Docker Desktop or OrbStack and start it",
    ),
    tool(
        "zig",
        &[&["zig", "version"]],
        &[Cloudflare],
        &[],
        "mise use -g zig@0.17.1",
    ),
    tool(
        "cargo-zigbuild",
        &[&["cargo-zigbuild", "--version"]],
        &[Cloudflare],
        &[],
        "cargo install --locked cargo-zigbuild",
    ),
    tool(
        "kubectl",
        &[&["kubectl", "version", "--client"]],
        &[Release],
        &["deploy-static", "k8s-runtime"],
        "install kubectl",
    ),
    tool(
        "kind",
        &[&["kind", "version"]],
        &[Release],
        &["k8s-runtime"],
        "install kind v0.33 or newer (brew install kind)",
    ),
    tool(
        "helm",
        &[&["helm", "version", "--short"]],
        &[Release],
        &["k8s-runtime"],
        "install Helm 4 (brew install helm); k8s-runtime installs Envoy Gateway and Traefik from their charts",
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
mod tests;
