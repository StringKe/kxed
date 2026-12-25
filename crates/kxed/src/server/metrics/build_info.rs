use super::{metric_label, write_family};
use std::fmt::Write as _;

pub(crate) const KXED_VERSION: &str = env!("CARGO_PKG_VERSION");
const FRAMEWORK_REVISION: &str = env!("KXED_FRAMEWORK_REVISION");
pub(crate) const UNKNOWN_VERSION: &str = "unknown";
/// `App::version` 与 `App::revision` 的长度上限，超过时启动失败：label 值进每次抓取，不能由应用无限放大。
pub(crate) const MAX_APP_VERSION_BYTES: usize = 64;

/// 编译期由 `build.rs` 写入的 `kxed` 框架 Git 修订号；非 git 源码包回退为 `unknown`。
pub(crate) fn kxed_revision() -> &'static str {
    if FRAMEWORK_REVISION.is_empty() {
        UNKNOWN_VERSION
    } else {
        FRAMEWORK_REVISION
    }
}

/// 镜像构建时由 `KXED_BUILD_REVISION` 写入 VCS 修订号，本地构建为 `unknown`。
pub(crate) fn build_revision() -> &'static str {
    option_env!("KXED_BUILD_REVISION")
        .filter(|revision| !revision.is_empty())
        .unwrap_or(UNKNOWN_VERSION)
}

/// 业务应用修订号解析顺序：显式 `App::revision(...)` > 编译期 `option_env!("KXED_BUILD_REVISION")` > `unknown`。
/// 构建身份在编译期冻结，不接受运行期环境变量覆写。
pub(crate) fn resolve_app_revision(explicit: Option<&str>) -> String {
    if let Some(revision) = explicit.filter(|revision| !revision.is_empty()) {
        return revision.to_owned();
    }
    build_revision().to_owned()
}

/// `abort` 下任何 handler panic 都会结束整个进程，告警按这个 label 找出这样构建的副本。
pub(crate) const PANIC_STRATEGY: &str = if cfg!(panic = "abort") {
    "abort"
} else {
    "unwind"
};

pub(crate) fn render(output: &mut String, app_version: &str, app_revision: &str) {
    write_family(
        output,
        "kxed_build_info",
        "gauge",
        "Constant 1 labelled with the kxed, application and Fabric HELLO versions, revisions and the panic strategy of this process.",
    );
    let _ = writeln!(
        output,
        "kxed_build_info{{kxed_version=\"{}\",app_version=\"{}\",hello_version=\"{}\",revision=\"{}\",kxed_revision=\"{}\",panic_strategy=\"{PANIC_STRATEGY}\"}} 1",
        metric_label(KXED_VERSION),
        metric_label(app_version),
        kxed_runtime::fabric::HELLO_VERSION,
        metric_label(app_revision),
        metric_label(kxed_revision()),
    );
}

#[cfg(test)]
mod tests {
    use super::{
        KXED_VERSION, UNKNOWN_VERSION, build_revision, kxed_revision, render, resolve_app_revision,
    };
    use std::path::Path;
    use std::process::Command;

    #[test]
    fn kxed_revision_embeds_compile_time_git_sha() {
        let rev = kxed_revision();
        assert_ne!(
            rev, UNKNOWN_VERSION,
            "git checkout must embed framework SHA"
        );
        let hex_part = rev.strip_suffix("-dirty").unwrap_or(rev);
        assert!(
            hex_part.len() >= 12 && hex_part.chars().all(|c| c.is_ascii_hexdigit()),
            "unexpected framework revision format: {rev}"
        );
    }

    #[test]
    fn render_exports_both_application_and_framework_revisions() {
        let mut output = String::new();
        render(&mut output, "2.3.4", "app-deadbeef01");
        let line = output
            .lines()
            .find(|line| line.starts_with("kxed_build_info{"))
            .expect("kxed_build_info line");
        assert!(
            line.contains(&format!("kxed_version=\"{KXED_VERSION}\"")),
            "{line}"
        );
        assert!(line.contains("app_version=\"2.3.4\""), "{line}");
        assert!(line.contains("revision=\"app-deadbeef01\""), "{line}");
        assert!(
            line.contains(&format!("kxed_revision=\"{}\"", kxed_revision())),
            "{line}"
        );
        assert!(line.ends_with("} 1"), "{line}");
    }

    #[test]
    fn resolve_app_revision_prefers_explicit_value() {
        assert_eq!(
            resolve_app_revision(Some("app-1234567890ab")),
            "app-1234567890ab"
        );
    }

    #[test]
    #[allow(unsafe_code)]
    fn runtime_env_cannot_override_compile_time_revision() {
        struct EnvRestore(Option<std::ffi::OsString>);
        impl Drop for EnvRestore {
            #[allow(unsafe_code)]
            fn drop(&mut self) {
                // SAFETY: 本测试通过 cargo nextest 在独立子进程中执行（或 `--test-threads=1`），退出前恢复原值，无并发线程读写进程环境。
                unsafe {
                    match &self.0 {
                        Some(previous) => std::env::set_var("KXED_BUILD_REVISION", previous),
                        None => std::env::remove_var("KXED_BUILD_REVISION"),
                    }
                }
            }
        }
        let _restore = EnvRestore(std::env::var_os("KXED_BUILD_REVISION"));
        // SAFETY: 本测试通过 cargo nextest 在独立子进程中执行（或 `--test-threads=1`），由 EnvRestore 在退出时恢复，无并发线程读写进程环境。
        unsafe {
            std::env::set_var("KXED_BUILD_REVISION", "forged-runtime-sha");
        }
        assert_eq!(resolve_app_revision(None), build_revision());
        assert_ne!(resolve_app_revision(None), "forged-runtime-sha");
    }

    fn run_checked(dir: &Path, program: &str, args: &[&str], envs: &[(&str, &Path)]) -> String {
        let mut command = Command::new(program);
        command.args(args).current_dir(dir);
        for (key, value) in envs {
            command.env(key, value);
        }
        let output = command.output().expect("spawn command");
        assert!(
            output.status.success(),
            "{program} {args:?} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    fn build_script_tracks_clean_dirty_clean_across_incremental_rebuilds() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let target_dir = root.join("target");
        std::fs::create_dir_all(root.join("src")).expect("create src");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"rev-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .expect("write Cargo.toml");
        let build_rs_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
        std::fs::copy(&build_rs_src, root.join("build.rs")).expect("copy build.rs");
        let clean_main = "fn main() { println!(\"{}\", env!(\"KXED_FRAMEWORK_REVISION\")); }\n";
        std::fs::write(root.join("src/main.rs"), clean_main).expect("write main.rs");

        run_checked(root, "git", &["init"], &[]);
        run_checked(root, "git", &["config", "user.name", "kxed-test"], &[]);
        run_checked(
            root,
            "git",
            &["config", "user.email", "kxed-test@example.com"],
            &[],
        );
        run_checked(
            root,
            "git",
            &["add", "Cargo.toml", "build.rs", "src/main.rs"],
            &[],
        );
        run_checked(root, "git", &["commit", "-m", "init"], &[]);
        let expected_sha = run_checked(root, "git", &["rev-parse", "--short=12", "HEAD"], &[]);
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let env_target = [("CARGO_TARGET_DIR", target_dir.as_path())];

        let first = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(first, expected_sha, "clean checkout must omit -dirty");

        std::fs::write(
            root.join("src/main.rs"),
            format!("{clean_main}// dirty tracked change\n"),
        )
        .expect("dirty main.rs");
        let second = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(
            second,
            format!("{expected_sha}-dirty"),
            "modifying a tracked source file must trigger build.rs and append -dirty"
        );

        run_checked(root, "git", &["checkout", "--", "src/main.rs"], &[]);
        let third = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(
            third, expected_sha,
            "restoring a tracked source file must clear -dirty on incremental rebuild"
        );
    }

    #[test]
    fn build_script_tracks_third_party_path_dependency_without_index_refresh() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let target_dir = root.join("target");
        let helper_src = root.join("third_party/helper/src");
        std::fs::create_dir_all(root.join("src")).expect("create src");
        std::fs::create_dir_all(&helper_src).expect("create helper src");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"rev-tp-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nhelper = { path = \"third_party/helper\" }\n",
        )
        .expect("write Cargo.toml");
        std::fs::write(
            root.join("third_party/helper/Cargo.toml"),
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .expect("write helper Cargo.toml");
        let helper_lib = helper_src.join("lib.rs");
        let clean_helper = "pub fn tag() -> &'static str { \"v1\" }\n";
        std::fs::write(&helper_lib, clean_helper).expect("write helper lib.rs");
        let build_rs_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
        std::fs::copy(&build_rs_src, root.join("build.rs")).expect("copy build.rs");
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() { println!(\"{} {}\", helper::tag(), env!(\"KXED_FRAMEWORK_REVISION\")); }\n",
        )
        .expect("write main.rs");

        run_checked(root, "git", &["init"], &[]);
        run_checked(root, "git", &["config", "user.name", "kxed-test"], &[]);
        run_checked(
            root,
            "git",
            &["config", "user.email", "kxed-test@example.com"],
            &[],
        );
        run_checked(
            root,
            "git",
            &[
                "add",
                "Cargo.toml",
                "build.rs",
                "src/main.rs",
                "third_party/helper/Cargo.toml",
                "third_party/helper/src/lib.rs",
            ],
            &[],
        );
        run_checked(root, "git", &["commit", "-m", "init"], &[]);
        let expected_sha = run_checked(root, "git", &["rev-parse", "--short=12", "HEAD"], &[]);
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let env_target = [("CARGO_TARGET_DIR", target_dir.as_path())];

        let first = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(first, format!("v1 {expected_sha}"));

        let index_path = root.join(".git/index");
        let index_mtime_before = std::fs::metadata(&index_path)
            .expect("index metadata")
            .modified()
            .expect("index mtime");

        std::fs::write(&helper_lib, "pub fn tag() -> &'static str { \"v2\" }\n")
            .expect("dirty helper lib.rs");
        let second = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(
            second,
            format!("v2 {expected_sha}-dirty"),
            "editing third_party path dependency must re-run build.rs without refreshing .git/index"
        );
        let index_mtime_after = std::fs::metadata(&index_path)
            .expect("index metadata")
            .modified()
            .expect("index mtime");
        assert_eq!(
            index_mtime_before, index_mtime_after,
            ".git/index must remain untouched by the build"
        );

        std::fs::write(&helper_lib, clean_helper).expect("restore helper lib.rs");
        let third = run_checked(root, &cargo, &["run", "--quiet", "--offline"], &env_target);
        assert_eq!(
            third,
            format!("v1 {expected_sha}"),
            "restoring third_party path dependency must clear -dirty on incremental rebuild"
        );
    }
}
