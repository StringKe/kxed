use super::super::{Tracked, code_paths, curl, tools};

fn tree() -> Tracked {
    let files = [
        "Cargo.toml",
        "crates/kxed/Cargo.toml",
        "crates/kxed/src/lib.rs",
        "examples/app/Cargo.toml",
        "examples/app/README.md",
        "examples/app/src/db.rs",
        "docs/ops/RUNBOOK.md",
        "docs/ops/alerts.yaml",
    ];
    Tracked::new(files.map(str::to_owned))
}

#[test]
fn paths_resolve_against_the_package_the_document_directory_or_the_root() {
    let tracked = tree();
    let package = "`src/db.rs` 与 `src/db.rs:12`，`./src/db.rs#L3`。\n";
    assert_eq!(
        code_paths::check("examples/app/README.md", package, &tracked),
        Vec::<String>::new()
    );
    let sibling = "`ops/alerts.yaml` 与 `crates/kxed/src/lib.rs`，目录 `crates/kxed/`。\n";
    assert_eq!(
        code_paths::check("docs/README.md", sibling, &tracked),
        Vec::<String>::new()
    );
    assert_eq!(
        code_paths::check(
            "docs/ops/RUNBOOK.md",
            "`alerts.yaml` `../ops/alerts.yaml`\n",
            &tracked
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_missing_repository_path_fails() {
    let tracked = tree();
    let found = code_paths::check(
        "examples/app/README.md",
        "改 `src/sessions.rs`。\n\n见 `docs/GONE.md`。\n",
        &tracked,
    );
    assert_eq!(
        found,
        vec![
            "examples/app/README.md:1: `src/sessions.rs` is not a file in the package, next to the document or under the repository root",
            "examples/app/README.md:3: `docs/GONE.md` is not a file in the package, next to the document or under the repository root",
        ]
    );
}

#[test]
fn names_keys_urls_generated_and_application_paths_are_not_checked() {
    let tracked = tree();
    let prose = "`session.toml` `tasks.execution.enabled` `1.98.1` `target/debug/x.rs` `src/main.rs` `config/app.toml` `https://x.io/a/b.md` `kxed::a/b.rs` `crates/*/src/lib.rs` `/tmp/x.json` `crates/kxed`\n\n```text\ncrates/gone.rs\n```\n";
    assert_eq!(
        code_paths::check("docs/README.md", prose, &tracked),
        Vec::<String>::new()
    );
    assert!(code_paths::skipped("CHANGELOG.md", &[]));
    let guides = ["docs/guide/01-start.md".to_owned()];
    assert!(code_paths::skipped("docs/guide/01-start.md", &guides));
    assert!(!code_paths::skipped("docs/reference/SPEC.md", &guides));
}

#[test]
fn only_listed_reader_roots_skip_the_check_and_misspelled_first_segments_fail() {
    let tracked = tree();
    for document in ["examples/app/README.md", "docs/README.md"] {
        assert_eq!(
            code_paths::check(document, "模板 `errors/4xx.html`。\n", &tracked),
            Vec::<String>::new()
        );
    }
    let misspelled = "`exmaples/app/src/db.rs` `capabilites/task/README.md` `retired/gone.yaml`\n";
    let found = code_paths::check("docs/README.md", misspelled, &tracked);
    assert_eq!(found.len(), 3, "{found:?}");
    for (failure, path) in found.iter().zip(["exmaples/", "capabilites/", "retired/"]) {
        assert!(failure.contains(path), "{failure}");
    }
}

#[test]
fn a_cited_line_number_must_fall_on_a_non_blank_line_of_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("examples/app/src/db.rs");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "fn open() {}\n\nfn close() {}\n").unwrap();
    let tracked = tree();
    let check = |document: &str, source: &str| {
        code_paths::check_lines(directory.path(), document, source, &tracked).unwrap()
    };
    let current = "`src/db.rs:1` 与 `examples/app/src/db.rs:3`，不带行号的 `src/db.rs`。\n";
    assert_eq!(
        check("examples/app/README.md", current),
        Vec::<String>::new()
    );
    assert_eq!(
        check(
            "examples/app/README.md",
            "`src/db.rs:2`\n\n`src/db.rs:4` 与 `src/db.rs:0`\n"
        ),
        vec![
            "examples/app/README.md:1: `src/db.rs:2` cites line 2, but line 2 of examples/app/src/db.rs is blank; name the function or item instead, or update the line number",
            "examples/app/README.md:3: `src/db.rs:4` cites line 4, but examples/app/src/db.rs has 3 lines; name the function or item instead, or update the line number",
            "examples/app/README.md:3: `src/db.rs:0` cites line 0, but examples/app/src/db.rs has 3 lines; name the function or item instead, or update the line number",
        ]
    );
    let elsewhere = "读者工程的 `src/main.rs:900` 与不存在的 `docs/GONE.md:7`。\n";
    assert_eq!(check("docs/README.md", elsewhere), Vec::<String>::new());
}

const FULL_BACKEND: &str = "# full-backend\n\n## 运行\n\n```bash\noperator=\"$(cargo xtask full-backend-token)\"\nauth=\"authorization: Bearer $operator\"\ncurl --fail http://127.0.0.1:8080/plugins\ncurl --fail http://127.0.0.1:8080/healthz?x=1\ncurl --fail -H \"authorization: Bearer $operator\" http://127.0.0.1:8080/\ncurl --fail \\\n  -H \"Authorization: Bearer $operator\" \\\n  -d '{\"a\":1}' \\\n  http://127.0.0.1:8080/jobs/1\ncurl --fail -H \"$auth\" -X POST 'http://127.0.0.1:8080/tasks/sleep?ms=3'\ncurl --fail --header \"${auth}\" http://127.0.0.1:8080/rooms/a\n```\n\n## 安全边界\n\n| 入口 | 无凭据 | 用户 |\n| --- | --- | --- |\n| `/plugins`、`/healthz`、`/static/*` | 允许 | 允许 |\n| `/` | 401 | 允许 |\n| `/jobs/*` | 401 | 403 |\n";

#[test]
fn curl_to_public_paths_or_with_an_authorization_header_passes() {
    let public = curl::public_paths(FULL_BACKEND).unwrap();
    assert_eq!(public, vec!["/plugins", "/healthz", "/static/*"]);
    assert_eq!(
        curl::check(curl::FULL_BACKEND, FULL_BACKEND, &public),
        Vec::<String>::new()
    );
    let assets = "```bash\ncurl --fail http://127.0.0.1:8080/static/app.css | head\n```\n";
    assert_eq!(
        curl::check(curl::FULL_BACKEND, assets, &public),
        Vec::<String>::new()
    );
}

#[test]
fn curl_to_a_protected_path_without_authorization_fails() {
    let public = curl::public_paths(FULL_BACKEND).unwrap();
    let readme = "```bash\ntoken=abc\ncurl --fail http://127.0.0.1:8080/\ncurl --fail \\\n  -H 'content-type: application/json' \\\n  http://127.0.0.1:8080/jobs/1\ncurl -H \"$token\" http://127.0.0.1:8080/audit\n```\n\n```text\ncurl http://127.0.0.1:8080/\n```\n";
    assert_eq!(
        curl::check(curl::FULL_BACKEND, readme, &public),
        vec![
            "examples/full-backend/README.md:3: curl to / has no authorization header",
            "examples/full-backend/README.md:4: curl to /jobs/1 has no authorization header",
            "examples/full-backend/README.md:7: curl to /audit has no authorization header",
        ]
    );
    assert!(curl::public_paths("# x\n").is_err());
}

#[test]
fn only_readmes_that_run_full_backend_are_checked() {
    assert!(curl::applies(curl::FULL_BACKEND, ""));
    assert!(curl::applies(
        "examples/ops/README.md",
        "cargo run -p kxed-example-full-backend"
    ));
    assert!(!curl::applies(
        "examples/hello/README.md",
        "curl http://127.0.0.1:8080/"
    ));
    assert!(!curl::applies(
        "deploy/README.md",
        "kxed-example-full-backend"
    ));
}

const PREREQUISITES: &str = "# 贡献\n\n## 前置工具\n\n| 工具 | 用于 |\n|---|---|\n| rustup | 全部 |\n| vp（Vite+） | browser |\n| docker、kubectl | release |\n\n## 其他\n\n| 工具 | x |\n|---|---|\n| git | y |\n";

#[test]
fn the_prerequisite_table_matches_the_doctor_tools() {
    assert_eq!(
        tools::check(PREREQUISITES, &["rustup", "vp", "docker", "kubectl"]),
        Vec::<String>::new()
    );
    let names: Vec<&str> = crate::doctor::TOOLS.iter().map(|tool| tool.name).collect();
    assert!(
        names.contains(&"cargo-nextest") && names.contains(&"Chrome"),
        "{names:?}"
    );
}

#[test]
fn a_prerequisite_row_without_a_doctor_tool_or_a_missing_tool_fails() {
    let found = tools::check(PREREQUISITES, &["rustup", "vp", "docker", "openssl"]);
    assert_eq!(
        found,
        vec![
            "CONTRIBUTING.md:9: 前置工具 lists `kubectl`, which `cargo xtask doctor` does not check",
            "CONTRIBUTING.md section 前置工具 has no row for `openssl`, which `cargo xtask doctor` checks",
        ]
    );
    assert_eq!(
        tools::check("# 贡献\n", &["rustup"]),
        vec!["CONTRIBUTING.md has no table under 前置工具"]
    );
}
