use super::container;
use crate::support;
use anyhow::{ensure, Context, Result};
use std::path::Path;
use std::process::Command;

pub(super) const DEFAULT_PREFLIGHT: &str = "KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true";
pub(super) const SECURITY_PREFLIGHT: &str = "KXED__SECURITY__TRUSTED_PROXY__POLICY=peer";
const PREFLIGHT_COMMAND: &str = " /usr/local/bin/my-app config check";
const UNSET_POLICY: &str = "security.trusted_proxy.policy is unset";
const SECURITY_MAIN: &str = r#"use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .plugin(SecurityPlugin::new())
        .run()
        .await
}
"#;

/// deploy/README 的两条最短路径：预检行的前缀同时是运行时要写进部署清单的那一项。
pub(super) struct Variant {
    pub(super) label: &'static str,
    features: &'static [&'static str],
    main: Option<&'static str>,
    pub(super) preflight: &'static str,
}

pub(super) const VARIANTS: &[Variant] = &[
    Variant {
        label: "default",
        features: &[],
        main: None,
        preflight: DEFAULT_PREFLIGHT,
    },
    Variant {
        label: "SecurityPlugin",
        features: &["security"],
        main: Some(SECURITY_MAIN),
        preflight: SECURITY_PREFLIGHT,
    },
];

impl Variant {
    pub(super) fn manifest(&self) -> String {
        let features = if self.features.is_empty() {
            String::new()
        } else {
            let quoted: Vec<String> = self
                .features
                .iter()
                .map(|name| format!("\"{name}\""))
                .collect();
            format!(", features = [{}]", quoted.join(", "))
        };
        format!(
            "[package]\nname = \"my-app\"\nversion = \"0.0.1-alpha\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\nkxed = {{ path = \"kxed/crates/kxed\"{features} }}\n"
        )
    }

    pub(super) fn main(&self, root: &Path) -> Result<String> {
        match self.main {
            Some(source) => Ok(source.to_owned()),
            None => Ok(std::fs::read_to_string(
                root.join("examples/hello/src/main.rs"),
            )?),
        }
    }

    /// 改前缀的变体先用未改的模板构建一次，证明不改时预检拒绝构建，而不是放行一个缺来源地址策略的镜像。
    pub(super) fn verify(
        &self,
        template: &str,
        project: &Path,
        build: impl Fn(&str) -> Vec<String>,
    ) -> Result<()> {
        let dockerfile_path = project.join("Dockerfile");
        if self.preflight != DEFAULT_PREFLIGHT {
            std::fs::write(&dockerfile_path, template)?;
            rejected(Command::new("docker").args(build(template)))?;
        }
        let dockerfile = with_preflight(template, self.preflight)?;
        std::fs::write(&dockerfile_path, &dockerfile)?;
        support::run(Command::new("docker").args(build(&dockerfile)))?;
        let container = format!("kxed-template-smoke-{}-{}", std::process::id(), self.label);
        container::serve_ready(&container, self.preflight, self.label)
    }
}

/// 模板只有一行预检，换前缀不改动其余文本。
pub(super) fn with_preflight(template: &str, prefix: &str) -> Result<String> {
    let default = format!("RUN {DEFAULT_PREFLIGHT}{PREFLIGHT_COMMAND}");
    ensure!(
        template.matches(&default).count() == 1,
        "deploy/template/Dockerfile has no single `{default}` line"
    );
    Ok(template.replace(&default, &format!("RUN {prefix}{PREFLIGHT_COMMAND}")))
}

fn rejected(command: &mut Command) -> Result<()> {
    println!("+ {}", support::command_display(command));
    let output = command
        .output()
        .with_context(|| format!("could not run {}", support::command_display(command)))?;
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    rejection(output.status.success(), &log)
}

pub(super) fn rejection(built: bool, log: &str) -> Result<()> {
    let tail: Vec<&str> = log.lines().rev().take(40).collect();
    let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
    ensure!(
        !built,
        "the template built a SecurityPlugin app without changing the preflight prefix"
    );
    ensure!(
        log.contains(UNSET_POLICY),
        "the build failed, but not on the preflight's {UNSET_POLICY:?}:\n{tail}"
    );
    println!(
        "PASS: with the default prefix the build-time preflight rejects the SecurityPlugin app ({UNSET_POLICY})"
    );
    Ok(())
}
