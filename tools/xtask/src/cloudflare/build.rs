//! 交叉编译四个二进制，再在 `target/cloudflare/<容器>/` 下准备镜像上下文：Dockerfile、二进制、配置与（官网）文档。

use super::{Container, CONTAINERS, DEPLOY_DIR, WRANGLER};
use crate::doctor::{self, Purpose};
use crate::support;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// glibc 2.36 是 `debian:bookworm-slim` 的版本，链接到更高的符号版本时镜像里启动失败。
pub const ZIG_TARGET: &str = "x86_64-unknown-linux-gnu.2.36";
pub const TARGET: &str = "x86_64-unknown-linux-gnu";
/// 官网镜像里的文档根目录，与 `site.Dockerfile` 的 `KXED__SITE__DOCS_ROOT` 一致。
pub const DOCS_DIR: &str = "docs";
/// 上游副本与 fuzz 样本不是给读者的文档，不进镜像。
const SKIPPED_DOCS: [&str; 2] = ["third_party/", "fuzz/"];

/// 每个容器都带的部署 overlay：`KXED_ENV=production` 选中它；业务端口对 Worker 开放，运维端口只在容器内，Worker 把 `CF-Connecting-IP` 写进 `X-Forwarded-For`，只信任这一层。
pub const OVERLAY: [(&str, &str); 2] = [
    (
        "server.toml",
        "# 由 cargo xtask cloudflare build 生成。\n[http]\nbind = \"0.0.0.0:8080\"\n\n[management]\nbind = \"127.0.0.1:9090\"\n",
    ),
    (
        "security.toml",
        "# 由 cargo xtask cloudflare build 生成。\n[trusted_proxy]\npolicy = \"forwarded_headers\"\n",
    ),
];

/// 上下文里的一项：源（仓库或 target 下的绝对路径，`None` 表示生成的文本）与上下文内的相对路径。
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub source: Option<PathBuf>,
    pub text: Option<&'static str>,
    pub path: String,
}

pub fn run(deploy: bool) -> Result<()> {
    let plan: &[&str] = if deploy {
        &["cloudflare-build", "cloudflare-deploy"]
    } else {
        &["cloudflare-build"]
    };
    doctor::check(Purpose::Cloudflare, plan, false)?;
    let root = support::workspace_root();
    compile(&root)?;
    let target = support::target_directory(&root)?;
    let output = target.join("cloudflare");
    if output.exists() {
        fs::remove_dir_all(&output)
            .with_context(|| format!("could not clear {}", output.display()))?;
    }
    let markdown = markdown_files(&root)?;
    for container in CONTAINERS {
        let binary = target.join(TARGET).join("release").join(container.binary());
        require_amd64(&binary)?;
        let context = output.join(container.name);
        let entries = entries(&root, &binary, container, &markdown)?;
        write(&context, &entries)?;
        println!(
            "PASS {}: {} files in {}",
            container.name,
            entries.len(),
            context.display()
        );
    }
    if deploy {
        let directory = root.join(DEPLOY_DIR);
        support::run(Command::new("npm").current_dir(&directory).arg("ci"))?;
        support::run(
            Command::new("npx")
                .current_dir(&directory)
                .args(["--yes", WRANGLER, "deploy"]),
        )?;
    }
    Ok(())
}

fn compile(root: &Path) -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .args(["zigbuild", "--locked", "--release", "--target", ZIG_TARGET]);
    for container in CONTAINERS {
        command.args(["-p", &container.binary()]);
    }
    support::run(&mut command)
}

/// ELF 头的 `e_machine` 为 62（x86-64）才算目标架构，读前 20 个字节判定。
pub fn require_amd64(binary: &Path) -> Result<()> {
    let bytes = fs::read(binary).with_context(|| format!("could not read {}", binary.display()))?;
    if !is_amd64_elf(&bytes) {
        bail!("{} is not a linux x86-64 ELF executable", binary.display());
    }
    Ok(())
}

pub fn is_amd64_elf(bytes: &[u8]) -> bool {
    bytes.len() >= 20
        && bytes[..4] == *b"\x7fELF"
        && bytes[4] == 2
        && u16::from_le_bytes([bytes[18], bytes[19]]) == 62
}

/// 已跟踪与未忽略的 Markdown，与 code-shape 同一扫描范围。
fn markdown_files(root: &Path) -> Result<Vec<String>> {
    let listed = support::output(Command::new("git").current_dir(root).args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        "*.md",
    ]))?;
    let mut files: Vec<String> = listed
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|path| std::str::from_utf8(path).ok())
        .filter(|path| !path.is_empty() && root.join(path).is_file())
        .map(str::to_owned)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// 一个容器的上下文清单。配置目录照抄示例的 `config/`，再加部署 overlay；示例已有同名 overlay 文件时拒绝覆盖。
pub fn entries(
    root: &Path,
    binary: &Path,
    container: Container,
    markdown: &[String],
) -> Result<Vec<Entry>> {
    let mut entries = vec![
        Entry {
            source: Some(
                root.join(DEPLOY_DIR)
                    .join("containers")
                    .join(format!("{}.Dockerfile", container.name)),
            ),
            text: None,
            path: "Dockerfile".to_owned(),
        },
        Entry {
            source: Some(binary.to_path_buf()),
            text: None,
            path: format!("bin/{}", container.binary()),
        },
    ];
    let config = root.join("examples").join(container.example).join("config");
    for file in files_under(&config)? {
        entries.push(Entry {
            path: format!("config/{file}"),
            source: Some(config.join(&file)),
            text: None,
        });
    }
    for (name, text) in OVERLAY {
        let path = format!("config/environments/production/{name}");
        if entries.iter().any(|entry| entry.path == path) {
            bail!(
                "examples/{}/{} already exists; the Cloudflare overlay would replace it",
                container.example,
                path
            );
        }
        entries.push(Entry {
            source: None,
            text: Some(text),
            path,
        });
    }
    if container.name == "site" {
        for file in markdown
            .iter()
            .filter(|file| !SKIPPED_DOCS.iter().any(|skip| file.starts_with(skip)))
        {
            entries.push(Entry {
                source: Some(root.join(file)),
                text: None,
                path: format!("{DOCS_DIR}/{file}"),
            });
        }
    }
    Ok(entries)
}

fn files_under(directory: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let current = directory.join(&relative);
        for entry in fs::read_dir(&current)
            .with_context(|| format!("could not read {}", current.display()))?
        {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                found.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn write(context: &Path, entries: &[Entry]) -> Result<()> {
    for entry in entries {
        let destination = context.join(&entry.path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        match (&entry.source, entry.text) {
            (Some(source), _) => {
                fs::copy(source, &destination)
                    .with_context(|| format!("could not copy {}", source.display()))?;
            }
            (None, Some(text)) => fs::write(&destination, text)?,
            (None, None) => bail!("{} has no source", entry.path),
        }
    }
    Ok(())
}
