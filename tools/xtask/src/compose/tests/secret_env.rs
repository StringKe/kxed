use super::super::secret_env::{tracked_dotenv, validate};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::process::Command;

fn check(model: &Value, raw: &Value) -> anyhow::Result<()> {
    validate("n1", model, raw, &BTreeSet::new())
}

#[test]
fn secret_keys_are_only_interpolated_from_the_runner_environment() {
    for key in [
        "KXED_CREDENTIALS_KEY",
        "KXED__AUTH__JWT__SECRET",
        "KXED__APP__KEY",
    ] {
        for accepted in [
            json!({"services": {"app": {"environment": [format!("{key}=${{{key}:-}}"), "KXED_ENV=production".to_owned()]}}}),
            json!({"services": {"app": {"environment": [format!("{key}=")]}}}),
            json!({"services": {"app": {"environment": [key]}}}),
            json!({"services": {"app": {"environment": {key: null}}}}),
        ] {
            check(&json!({}), &accepted).unwrap();
        }
        for literal in [
            json!({"services": {"app": {"environment": [format!("{key}=c2VjcmV0LWtleQ==")]}}}),
            json!({"services": {"app": {"environment": [format!("{key}=${{A}}literal${{B}}")]}}}),
            json!({"services": {"app": {"environment": [format!("{key}=${{{key}:-c2VjcmV0}}")]}}}),
            json!({"services": {"app": {"environment": {key: "q+8/Zm9v="}}}}),
        ] {
            let error = check(&json!({}), &literal).unwrap_err();
            assert!(error.to_string().contains(key), "{error}");
        }
    }
}

/// `docker compose config --no-interpolate` 不展开 `env_file`，只有插值后的模型能看到文件里的键。
#[test]
fn rejects_a_secret_that_only_an_env_file_supplies() {
    let raw = json!({"services": {"app": {
        "env_file": [{"path": "/srv/app.env", "required": true}],
        "environment": {"KXED_ENV": "production"}
    }}});
    for key in [
        "KXED_CREDENTIALS_KEY",
        "KXED__SESSION__COOKIE__PROTECTION__KEY",
        "KXED__FABRIC__PSK",
    ] {
        for value in ["literal", ""] {
            let model = json!({"services": {"app": {"environment": {"KXED_ENV": "production", key: value}}}});
            let error = check(&model, &raw).unwrap_err().to_string();
            assert!(error.contains(key) && error.contains("env_file"), "{error}");
            assert!(!error.contains("literal"), "{error}");
        }
    }
    let raw =
        json!({"services": {"app": {"environment": {"KXED__APP__KEY": "${KXED__APP__KEY:-}"}}}});
    let model = json!({"services": {"app": {"environment": {"KXED__APP__KEY": ""}}}});
    check(&model, &raw).unwrap();
}

/// 不带值的写法取自 project 目录的 `.env` 或同服务 `env_file`；渲染前已剔除运行者环境里的密钥，插值后非空只能来自文件。
#[test]
fn rejects_a_passed_through_secret_that_a_file_supplies() {
    for key in [
        "KXED_CREDENTIALS_KEY",
        "KXED__AUTH__JWT__SECRET",
        "KXED__FABRIC__PSK",
    ] {
        let model = json!({"services": {"app": {"environment": {key: "literal"}}}});
        for (raw, dotenv) in [
            (
                json!({"services": {"app": {"environment": [key], "env_file": ["app.env"]}}}),
                BTreeSet::new(),
            ),
            (
                json!({"services": {"app": {"environment": {key: null}}}}),
                BTreeSet::from([key.to_owned()]),
            ),
            (
                json!({"services": {"app": {"environment": [format!("{key}=")]}}}),
                BTreeSet::new(),
            ),
        ] {
            let error = validate("n1", &model, &raw, &dotenv)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(key) && error.contains("without a value"),
                "{error}"
            );
            assert!(!error.contains("literal"), "{error}");
        }
        for rendered in [json!({key: null}), json!({key: ""}), json!({})] {
            let model = json!({"services": {"app": {"environment": rendered}}});
            check(
                &model,
                &json!({"services": {"app": {"environment": [key]}}}),
            )
            .unwrap();
        }
    }
}

#[test]
fn rejects_interpolating_a_secret_from_a_committed_dotenv() {
    let raw =
        json!({"services": {"app": {"environment": {"KXED_CREDENTIALS_KEY": "${RUNNER_KEY}"}}}});
    let model = json!({"services": {"app": {"environment": {"KXED_CREDENTIALS_KEY": "literal"}}}});
    validate("n1", &model, &raw, &BTreeSet::from(["OTHER".to_owned()])).unwrap();
    let error = validate(
        "n1",
        &model,
        &raw,
        &BTreeSet::from(["RUNNER_KEY".to_owned()]),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("RUNNER_KEY") && error.contains(".env"),
        "{error}"
    );
    assert!(!error.contains("literal"), "{error}");
}

fn git(root: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn only_a_committed_dotenv_next_to_the_first_compose_file_counts() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    git(root, &["init", "--quiet"]);
    std::fs::create_dir_all(root.join("deploy/n1")).unwrap();
    let file = "deploy/n1/compose.yaml";
    assert!(tracked_dotenv(root, file).unwrap().is_empty());
    std::fs::write(
        root.join("deploy/n1/.env"),
        "# runner\nexport KXED_CREDENTIALS_KEY=literal\nEMPTY=\nQUOTED=\"\"\nOTHER = 'x'\n",
    )
    .unwrap();
    assert!(tracked_dotenv(root, file).unwrap().is_empty());
    git(root, &["add", "deploy/n1/.env"]);
    assert_eq!(
        tracked_dotenv(root, file).unwrap(),
        BTreeSet::from(["KXED_CREDENTIALS_KEY".to_owned(), "OTHER".to_owned()])
    );
    assert!(
        tracked_dotenv(root, "deploy/compose.yaml")
            .unwrap()
            .is_empty()
    );
}
