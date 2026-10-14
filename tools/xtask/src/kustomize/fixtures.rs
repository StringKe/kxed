use crate::{compose, support};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

pub(crate) fn prepare(context: &str) -> Result<()> {
    if !matches!(
        context,
        "kind-kxed-runtime" | "kind-kxed-ingress-runtime" | "kind-kxed-rolling"
    ) {
        bail!("runtime fixtures require an explicit repository test context");
    }
    let namespace = support::output(kube(context).args([
        "get",
        "namespace",
        "kxed",
        "--ignore-not-found",
        "-o",
        "name",
    ]))?;
    if !namespace.stdout.is_empty() {
        bail!("runtime fixtures require a fresh kxed namespace; existing resources were preserved");
    }
    let root = tempfile::tempdir()?;
    let shared = compose::secrets::prepare_in(root.path(), "full-stack")?;
    let mesh = compose::secrets::prepare_in(root.path(), "split")?;
    let read = |directory: &std::path::Path, name| -> Result<String> {
        Ok(fs::read_to_string(directory.join(name))?
            .trim_end()
            .to_owned())
    };
    let resource_names = [
        "app.toml",
        "auth.toml",
        "database.toml",
        "redis.toml",
        "session.toml",
    ];
    let mut resources = Map::new();
    for name in resource_names {
        let content = fs::read_to_string(shared.join(name))?;
        resources.insert(name.to_owned(), Value::String(content));
    }
    let password = read(&shared, "postgres_password")?;
    let manifest = json!({"apiVersion": "v1", "kind": "List", "items": [
        {"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": "kxed"}},
        secret("kxed-resources", Value::Object(resources)),
        secret("kxed-task-storage", json!({"url": format!("postgres://kxed:{password}@postgres:5432/kxed")})),
        secret("kxed-fabric", json!({"psk": read(&mesh, "fabric_psk")?})),
        secret("kxed-data-passwords", json!({"postgres": password, "redis": read(&shared, "redis_password")?}))
    ]});
    let mut file = tempfile::NamedTempFile::new()?;
    serde_json::to_writer(&mut file, &manifest)?;
    file.flush()?;
    // kubectl 的失败输出可能包含 Secret 对象，准备失败时只报告操作结果。
    let status = kube(context)
        .args(["create", "-f"])
        .arg(file.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("could not create runtime fixture namespace and Secrets");
    }
    support::run(
        kube(context)
            .args(["apply", "-k"])
            .arg(support::workspace_root().join("tests/deploy/resources")),
    )?;
    for deployment in ["postgres", "redis"] {
        support::run(kube(context).args([
            "-n",
            "kxed",
            "rollout",
            "status",
            &format!("deployment/{deployment}"),
            "--timeout=180s",
        ]))?;
    }
    println!("PASS: runtime PostgreSQL, Redis and shared application Secrets are ready");
    Ok(())
}

fn kube(context: &str) -> Command {
    let mut command = Command::new("kubectl");
    command.args(["--context", context]);
    command
}

fn secret(name: &str, data: Value) -> Value {
    json!({"apiVersion": "v1", "kind": "Secret", "metadata": {"name": name, "namespace": "kxed"}, "type": "Opaque", "stringData": data})
}
