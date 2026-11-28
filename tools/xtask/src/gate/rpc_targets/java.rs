//! Java 客户端：golden `KxedRpc.java` 与现场生成的客户端都用 `javac --release 21 -Werror` 编译，再对示例服务跑 `Sample.java`。

use super::Site;
use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

/// jackson-databind 3.3.0 与它带入的 jackson-core、jackson-annotations；校验值与 Maven Central 发布的 `.sha256` 相同。
const JACKSON: &[(&str, &str)] = &[
    (
        "tools/jackson/core/jackson-databind/3.3.0/jackson-databind-3.3.0.jar",
        "856b7348bd08efe5791cf617cc3bed21f5f4a02569507c61e946666d13c33ba4",
    ),
    (
        "tools/jackson/core/jackson-core/3.3.0/jackson-core-3.3.0.jar",
        "1496eda4c353276416bd4f672fb3f98be95fb4c86707e8ffcebe04425d63aa63",
    ),
    (
        "com/fasterxml/jackson/core/jackson-annotations/2.23/jackson-annotations-2.23.jar",
        "e5b60c3088e0887b290ff9226394354589a1dad583743944b7f5538661056b4c",
    ),
];
const GOLDEN: &str = "crates/plugins/tests/rpc_java/generated/KxedRpc.java";
const SAMPLE: &str = "examples/rpc-clients/clients/java/Sample.java";

pub(super) fn run(site: &Site) -> Result<()> {
    let lib = super::fetch(&site.root, "java", JACKSON)?;
    let classpath = format!("{}/*", lib.display());
    javac(
        &classpath,
        &site.work.join("golden-classes"),
        &[&site.root.join(GOLDEN)],
    )?;
    let generated = site.work.join("java").join("KxedRpc.java");
    std::fs::create_dir_all(generated.parent().unwrap_or(&site.work))?;
    site.app(&[
        "rpc",
        "java",
        "--package",
        "dev.kxed.sample",
        &site.server_json.display().to_string(),
        &generated.display().to_string(),
    ])?;
    let classes = site.work.join("java-classes");
    javac(&classpath, &classes, &[&generated, &site.root.join(SAMPLE)])?;
    support::run(
        Command::new("java")
            .arg("-cp")
            .arg(format!("{}:{classpath}", classes.display()))
            .arg("dev.kxed.sample.Sample")
            .arg(&site.base_url),
    )
}

fn javac(classpath: &str, out: &Path, sources: &[&Path]) -> Result<()> {
    support::run(
        Command::new("javac")
            .args([
                "--release",
                "21",
                "-Xlint:all",
                "-Werror",
                "-cp",
                classpath,
                "-d",
            ])
            .arg(out)
            .args(sources),
    )
}
