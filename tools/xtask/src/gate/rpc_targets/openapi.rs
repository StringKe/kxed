//! OpenAPI 目标：取运行中示例的 `/openapi.json`，用固定版本的 `@redocly/cli` 按 `recommended` 规则 lint，有 error 即失败。

use super::Site;
use crate::protocol::http;
use crate::support;
use anyhow::{ensure, Result};
use std::path::Path;
use std::process::Command;

/// 升级时只改这一处，npm 元数据（`npm view @redocly/cli version`）给出当前版本。
const REDOCLY: &str = "@redocly/cli@2.82.0";
const CONFIG: &str = "tools/xtask/assets/redocly.yaml";
const DOCUMENT_PATH: &str = "/openapi.json";

pub(super) fn run(site: &Site) -> Result<()> {
    let response = http::request_to(
        "127.0.0.1",
        site.port,
        "127.0.0.1",
        "GET",
        DOCUMENT_PATH,
        None,
    )?;
    ensure!(
        response.status == 200,
        "{DOCUMENT_PATH} returned {}",
        response.status
    );
    let document = site.work.join("openapi.json");
    std::fs::write(&document, &response.body)?;
    support::run(&mut lint(&site.root.join(CONFIG), &document, &site.work))?;
    println!("PASS: {DOCUMENT_PATH} lints clean with {REDOCLY}");
    Ok(())
}

/// 在临时目录里运行，npx 不会读到仓库里的 `package.json`；关掉 redocly 的遥测上报。
fn lint(config: &Path, document: &Path, work: &Path) -> Command {
    let mut command = Command::new("npx");
    command
        .current_dir(work)
        .env("REDOCLY_TELEMETRY", "off")
        .args(["--yes", REDOCLY, "lint", "--config"])
        .arg(config)
        .arg(document);
    command
}

#[cfg(test)]
mod tests {
    use super::{lint, CONFIG, REDOCLY};
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn the_lint_runs_a_pinned_redocly_on_the_fetched_document_with_the_repository_config() {
        let command = lint(
            Path::new("/repo/tools/xtask/assets/redocly.yaml"),
            Path::new("/tmp/work/openapi.json"),
            Path::new("/tmp/work"),
        );
        assert_eq!(command.get_program(), "npx");
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "--yes",
                REDOCLY,
                "lint",
                "--config",
                "/repo/tools/xtask/assets/redocly.yaml",
                "/tmp/work/openapi.json"
            ]
        );
        assert_eq!(command.get_current_dir(), Some(Path::new("/tmp/work")));
        let envs: Vec<_> = command.get_envs().collect();
        assert_eq!(
            envs,
            [(OsStr::new("REDOCLY_TELEMETRY"), Some(OsStr::new("off")))]
        );
    }

    #[test]
    fn the_redocly_version_is_an_exact_release_not_a_range_or_a_tag() {
        let version = REDOCLY.strip_prefix("@redocly/cli@").expect("package name");
        let parts: Vec<&str> = version.split('.').collect();
        assert_eq!(parts.len(), 3, "{version}");
        assert!(
            parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())),
            "{version}"
        );
    }

    #[test]
    fn the_config_the_lint_passes_exists_in_the_repository() {
        let config = crate::support::workspace_root().join(CONFIG);
        assert!(config.is_file(), "{}", config.display());
    }
}
