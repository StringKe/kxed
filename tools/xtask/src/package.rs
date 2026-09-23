use crate::support;
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;

struct Package {
    name: &'static str,
    path: &'static str,
    dependencies: &'static [&'static str],
}

const PACKAGES: &[Package] = &[
    Package {
        name: "kxed-core",
        path: "crates/core",
        dependencies: &[],
    },
    Package {
        name: "kxed-fabric",
        path: "crates/fabric",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-resident",
        path: "capabilities/resident",
        dependencies: &["kxed-core", "kxed-fabric", "kxed-macros"],
    },
    Package {
        name: "kxed-macros",
        path: "crates/macros",
        dependencies: &[],
    },
    Package {
        name: "kxed-task",
        path: "capabilities/task",
        dependencies: &["kxed-core", "kxed-macros"],
    },
    Package {
        name: "kxed-event",
        path: "capabilities/event",
        dependencies: &["kxed-core", "kxed-fabric", "kxed-macros"],
    },
    Package {
        name: "kxed-presence",
        path: "capabilities/presence",
        dependencies: &["kxed-core", "kxed-fabric"],
    },
    Package {
        name: "kxed-plugin-auth",
        path: "plugins/auth",
        dependencies: &["kxed-core", "kxed-plugin-session"],
    },
    Package {
        name: "kxed-plugin-authz",
        path: "plugins/authz",
        dependencies: &["kxed-core", "kxed-plugin-auth"],
    },
    Package {
        name: "kxed-plugin-cache",
        path: "plugins/cache",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-redis",
        path: "plugins/redis",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-seaorm",
        path: "plugins/seaorm",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-security",
        path: "plugins/security",
        dependencies: &["kxed-core"],
    },
    Package {
        name: "kxed-plugin-session",
        path: "plugins/session",
        dependencies: &["kxed-core", "kxed-plugin-redis"],
    },
    Package {
        name: "kxed-livecell",
        path: "plugins/livecell/engine",
        dependencies: &[],
    },
    Package {
        name: "kxed-livecell-sdui",
        path: "plugins/livecell/sdui",
        dependencies: &["kxed-livecell"],
    },
    Package {
        name: "kxed-livecell-fly",
        path: "plugins/livecell/fly",
        dependencies: &["kxed-livecell", "kxed-livecell-sdui"],
    },
    Package {
        name: "kxed-plugin-livecell",
        path: "plugins/livecell/plugin",
        dependencies: &[
            "kxed-core",
            "kxed-livecell",
            "kxed-livecell-sdui",
            "kxed-livecell-fly",
            "kxed-plugin-auth",
            "kxed-plugin-authz",
            "kxed-plugin-session",
            "kxed-plugin-security",
        ],
    },
    Package {
        name: "kxed",
        path: "crates/kxed",
        dependencies: &[
            "kxed-core",
            "kxed-fabric",
            "kxed-resident",
            "kxed-task",
            "kxed-event",
            "kxed-presence",
            "kxed-macros",
            "kxed-plugin-auth",
            "kxed-plugin-authz",
            "kxed-plugin-cache",
            "kxed-plugin-redis",
            "kxed-plugin-seaorm",
            "kxed-plugin-security",
            "kxed-plugin-session",
            "kxed-livecell",
            "kxed-livecell-sdui",
            "kxed-plugin-livecell",
            "kxed-livecell-fly",
        ],
    },
];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    check_package_metadata(&root)?;
    package_all(&root)?;
    check_external_consumers(&root)?;
    println!(
        "PASS: packaged {} crates and ran facade and direct consumers",
        PACKAGES.len()
    );
    Ok(())
}

fn check_package_metadata(root: &Path) -> Result<()> {
    let metadata = workspace_metadata(root)?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    for expected in PACKAGES {
        let package = packages
            .iter()
            .find(|package| package["name"].as_str() == Some(expected.name))
            .with_context(|| format!("cargo metadata omitted {}", expected.name))?;
        let documentation = format!("https://docs.rs/{}", expected.name);
        if package["documentation"].as_str() != Some(documentation.as_str()) {
            bail!("{} must declare its docs.rs URL", expected.name);
        }
        let readme = package["readme"]
            .as_str()
            .with_context(|| format!("{} must declare a README", expected.name))?;
        let readme_path = root.join(expected.path).join(readme);
        if !readme_path.is_file() {
            bail!(
                "{} README is missing: {}",
                expected.name,
                readme_path.display()
            );
        }
    }
    Ok(())
}

fn package_all(root: &Path) -> Result<()> {
    for package in PACKAGES {
        let mut command = Command::new("cargo");
        command.current_dir(root).args([
            "package",
            "--locked",
            "--allow-dirty",
            "--no-verify",
            "-p",
            package.name,
        ]);
        for dependency in package.dependencies {
            let dependency = by_name(dependency)?;
            command.args([
                "--config",
                &format!(
                    "patch.crates-io.{}.path=\"{}\"",
                    dependency.name, dependency.path
                ),
            ]);
        }
        support::run(&mut command)?;
    }
    Ok(())
}

fn by_name(name: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.name == name)
        .with_context(|| format!("unknown package dependency {name}"))
}

fn package_version<'a>(metadata: &'a Value, name: &str) -> Result<&'a str> {
    metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .find(|package| package["name"].as_str() == Some(name))
        .with_context(|| format!("cargo metadata omitted {name}"))?["version"]
        .as_str()
        .with_context(|| format!("{name} is missing a version in cargo metadata"))
}

fn workspace_metadata(root: &Path) -> Result<Value> {
    let output = support::output(Command::new("cargo").current_dir(root).args([
        "metadata",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
    ]))?;
    serde_json::from_slice(&output.stdout).context("invalid cargo metadata")
}

fn target_directory(metadata: &Value) -> Result<PathBuf> {
    let directory = metadata["target_directory"]
        .as_str()
        .context("cargo metadata omitted target_directory")?;
    Ok(PathBuf::from(directory))
}

fn unpack_all(root: &Path, destination: &Path) -> Result<BTreeMap<String, PathBuf>> {
    std::fs::create_dir_all(destination)?;
    let metadata = workspace_metadata(root)?;
    let package_dir = target_directory(&metadata)?.join("package");
    let mut unpacked = BTreeMap::new();
    for package in PACKAGES {
        // 每个 crate 独立读取 cargo metadata 里的实际 version，而不是假设与 xtask 自身编译时
        // 的 workspace version 一致：一旦某个 crate 未来把 `version.workspace = true` 换成
        // 显式 version，archive 文件名会分叉，此处的错误要直接点出分叉而不是让人去猜文件去哪了。
        let published_version = package_version(&metadata, package.name)?;
        let folder = format!("{}-{}", package.name, published_version);
        let archive_path = package_dir.join(format!("{folder}.crate"));
        if !archive_path.is_file() {
            bail!(
                "missing package archive: {} (cargo metadata reports {} at version {}; \
                 confirm `cargo package -p {}` ran and its Cargo.toml version has not diverged \
                 from the workspace version used to build this archive name)",
                archive_path.display(),
                package.name,
                published_version,
                package.name,
            );
        }
        let archive = File::open(&archive_path)
            .with_context(|| format!("could not open {}", archive_path.display()))?;
        Archive::new(GzDecoder::new(archive))
            .unpack(destination)
            .with_context(|| format!("could not unpack {}", archive_path.display()))?;
        let folder = destination.join(folder);
        if !folder.join("README.md").is_file() {
            bail!("{} package archive omitted README.md", package.name);
        }
        unpacked.insert(package.name.to_owned(), folder);
    }
    Ok(unpacked)
}

fn check_external_consumers(root: &Path) -> Result<()> {
    let temporary = tempfile::Builder::new().prefix("kxed-package-").tempdir()?;
    let unpacked = unpack_all(root, &temporary.path().join("crates"))?;
    let target = temporary.path().join("target");
    for fixture in [
        "package-consumer",
        "plugin-consumer",
        "official-plugin-consumer",
        "direct-plugin-consumer",
        "renamed-facade-consumer",
        "ws-plugin-consumer",
        "fly-consumer",
        "fly-seaorm-consumer",
        "task-redis-consumer",
    ] {
        let consumer = temporary.path().join(fixture);
        copy_directory(&root.join("tests/repo/fixtures").join(fixture), &consumer)?;
        std::fs::create_dir(consumer.join(".cargo"))?;
        std::fs::write(
            consumer.join(".cargo/config.toml"),
            consumer_patch_config(&unpacked),
        )?;
        for arguments in [&["generate-lockfile"][..], &["check", "--locked"][..]] {
            consumer_command(arguments, &consumer, &target)?;
        }
        consumer_command(&["run", "--locked", "--quiet"], &consumer, &target)?;
    }
    Ok(())
}

fn consumer_command(arguments: &[&str], consumer: &Path, target: &Path) -> Result<()> {
    support::run(
        Command::new("cargo")
            .args(arguments)
            .current_dir(consumer)
            .env("CARGO_TARGET_DIR", target)
            .env("CARGO_TERM_COLOR", "never"),
    )
}

fn consumer_patch_config(unpacked: &BTreeMap<String, PathBuf>) -> String {
    let mut config = String::from("[patch.crates-io]\n");
    for (package, path) in unpacked {
        config.push_str(&format!(
            "{package} = {{ path = {:?} }}\n",
            path.to_string_lossy()
        ));
    }
    config
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    std::fs::create_dir(destination)
        .with_context(|| format!("could not create {}", destination.display()))?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        } else {
            bail!("package fixture may only contain files and directories");
        }
    }
    Ok(())
}
