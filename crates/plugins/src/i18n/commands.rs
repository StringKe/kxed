//! Fluent 词库完整性检查命令：`./app i18n check`。

use crate::i18n::{I18nConfig, I18nPlugin};
use kxed_core::command::{Command, Output};
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::{check_catalog_integrity, I18nIntegrityReport};
use serde_json::{json, Value};
use std::path::PathBuf;

kxed_core::command_group!("i18n", "Inspect and validate Fluent translation catalogs");

#[derive(Command)]
#[command(
    name = "i18n check",
    offline,
    owners = [I18nPlugin],
    about = "Check Fluent catalogs for syntax errors, missing or extra keys, empty values, and placeholder mismatches",
    long_about = "Scans <dir>/<locale>/*.ftl using i18n.dir (or --dir), validates Fluent syntax, and compares every locale in i18n.supported against i18n.default_locale for missing keys, extra keys, empty values, and {$var} placeholder mismatches. Exits non-zero when any issue is found. Pass --json for machine-readable CI output."
)]
struct I18nCheck {
    #[arg(
        long,
        value_name = "DIR",
        help = "Override the catalog directory from i18n.dir"
    )]
    dir: Option<PathBuf>,
}

impl Command for I18nCheck {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let config = ctx.config::<I18nConfig>()?;
        let (default_locale, supported) = config
            .locales()
            .map_err(|error| AppErr::bad_request(error.to_string()))?;
        let dir = self.dir.unwrap_or_else(|| config.dir.clone());
        let report = check_catalog_integrity(&dir, &default_locale, &supported);
        let output = Output::Value(report_to_json(&report));
        if report.is_clean() {
            Ok(output)
        } else {
            Ok(output.failed())
        }
    }
}

pub(crate) fn report_to_json(report: &I18nIntegrityReport) -> Value {
    json!({
        "dir": report.dir.display().to_string(),
        "default_locale": report.default_locale.as_str(),
        "supported": report.supported.iter().map(|locale| locale.as_str()).collect::<Vec<_>>(),
        "checked_files": report.checked_files,
        "baseline_keys": report.baseline_keys,
        "clean": report.is_clean(),
        "issue_count": report.issue_count(),
        "syntax_errors": report.syntax_errors.iter().map(|issue| json!({
            "locale": issue.locale,
            "file": issue.file.as_ref().map(|path| path.display().to_string()),
            "message": issue.message,
        })).collect::<Vec<_>>(),
        "missing_keys": report.missing_keys.iter().map(|issue| json!({
            "locale": issue.locale.as_str(),
            "key": issue.key,
        })).collect::<Vec<_>>(),
        "extra_keys": report.extra_keys.iter().map(|issue| json!({
            "locale": issue.locale.as_str(),
            "key": issue.key,
        })).collect::<Vec<_>>(),
        "empty_values": report.empty_values.iter().map(|issue| json!({
            "locale": issue.locale.as_str(),
            "key": issue.key,
        })).collect::<Vec<_>>(),
        "placeholder_mismatches": report.placeholder_mismatches.iter().map(|issue| json!({
            "locale": issue.locale.as_str(),
            "key": issue.key,
            "expected": issue.expected.iter().collect::<Vec<_>>(),
            "actual": issue.actual.iter().collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::command::offline_state;
    use kxed_core::ConfigLoader;
    use std::fs;

    fn ctx_with_i18n(dir: &std::path::Path, supported: &[&str]) -> AppCtx {
        let repository = ConfigLoader::testing()
            .with_override(
                "i18n",
                json!({
                    "dir": dir.display().to_string(),
                    "default_locale": "en",
                    "supported": supported,
                }),
            )
            .expect("override")
            .load()
            .expect("repo");
        let state = offline_state(repository).expect("offline state");
        AppCtx::new(state)
    }

    fn write_ftl(root: &std::path::Path, rel: &str, content: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    #[tokio::test]
    async fn i18n_check_command_succeeds_for_clean_catalog_and_fails_for_issues() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_ftl(dir.path(), "en/main.ftl", "hello = Hello, { $name }!\n");
        write_ftl(dir.path(), "zh-CN/main.ftl", "hello = 你好，{ $name }！\n");

        let ctx = ctx_with_i18n(dir.path(), &["en", "zh-CN"]);
        let output = I18nCheck { dir: None }.run(&ctx).await.expect("run");
        assert!(!output.is_failed());
        let json = output.to_json();
        assert_eq!(json["clean"], true);
        assert_eq!(json["issue_count"], 0);
        assert_eq!(json["baseline_keys"], 1);

        // 引入缺 key 与占位符不一致后，命令仍输出完整 JSON 报告且返回 failed（非零退出码）。
        write_ftl(
            dir.path(),
            "en/main.ftl",
            "hello = Hello, { $name }!\nbye = Bye\n",
        );
        write_ftl(dir.path(), "zh-CN/main.ftl", "hello = 你好，{ $who }！\n");
        let failed_output = I18nCheck { dir: None }.run(&ctx).await.expect("run");
        assert!(failed_output.is_failed());
        let json = failed_output.to_json();
        assert_eq!(json["clean"], false);
        assert_eq!(json["missing_keys"].as_array().expect("missing").len(), 1);
        assert_eq!(
            json["placeholder_mismatches"]
                .as_array()
                .expect("mismatches")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn i18n_check_command_respects_dir_override() {
        let configured = tempfile::tempdir().expect("configured");
        let override_dir = tempfile::tempdir().expect("override");
        write_ftl(override_dir.path(), "en/app.ftl", "ok = OK\n");
        write_ftl(override_dir.path(), "zh-CN/app.ftl", "ok = 确定\n");

        let ctx = ctx_with_i18n(configured.path(), &["en", "zh-CN"]);
        let output = I18nCheck {
            dir: Some(override_dir.path().to_path_buf()),
        }
        .run(&ctx)
        .await
        .expect("run");
        assert!(!output.is_failed());
        assert_eq!(output.to_json()["clean"], true);
    }

    #[tokio::test]
    async fn i18n_check_is_registered_offline_and_dispatches_via_command_registration() {
        use kxed_core::command::{command_registrations, CommandTier, ParsedArgs};

        let registration = command_registrations()
            .into_iter()
            .find(|reg| reg.path == ["i18n", "check"])
            .expect("i18n check should be registered");
        assert_eq!(registration.tier, CommandTier::Offline);

        let dir = tempfile::tempdir().expect("tempdir");
        write_ftl(dir.path(), "en/main.ftl", "title = Home\n");
        write_ftl(dir.path(), "zh-CN/main.ftl", "title = 首页\n");

        let ctx = ctx_with_i18n(dir.path(), &["en", "zh-CN"]);
        let parsed = (registration.parse)(&ParsedArgs::default()).expect("parse default args");
        let output = (registration.run)(parsed, ctx).await.expect("dispatch run");
        assert!(!output.is_failed());
        assert_eq!(output.to_json()["clean"], true);
    }
}
