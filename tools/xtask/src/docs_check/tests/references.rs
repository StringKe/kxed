use super::super::{changelog, code_paths, curl, tools, upgrading, Tracked};
use std::collections::BTreeSet;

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
    assert!(code_paths::skipped("docs/verification/2026.md", &[]));
    let guides = ["docs/guide/01-start.md".to_owned()];
    assert!(code_paths::skipped("docs/guide/01-start.md", &guides));
    assert!(!code_paths::skipped("docs/SPEC.md", &guides));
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

const FULL_BACKEND: &str ="# full-backend\n\n## 运行\n\n```bash\noperator=\"$(cargo xtask full-backend-token)\"\nauth=\"authorization: Bearer $operator\"\ncurl --fail http://127.0.0.1:8080/plugins\ncurl --fail http://127.0.0.1:8080/healthz?x=1\ncurl --fail -H \"authorization: Bearer $operator\" http://127.0.0.1:8080/\ncurl --fail \\\n  -H \"Authorization: Bearer $operator\" \\\n  -d '{\"a\":1}' \\\n  http://127.0.0.1:8080/jobs/1\ncurl --fail -H \"$auth\" -X POST 'http://127.0.0.1:8080/tasks/sleep?ms=3'\ncurl --fail --header \"${auth}\" http://127.0.0.1:8080/rooms/a\n```\n\n## 安全边界\n\n| 入口 | 无凭据 | 用户 |\n| --- | --- | --- |\n| `/plugins`、`/healthz`、`/static/*` | 允许 | 允许 |\n| `/` | 401 | 允许 |\n| `/jobs/*` | 401 | 403 |\n";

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

#[test]
fn every_breaking_change_links_to_an_upgrading_anchor() {
    let linked = "# Changelog\n\n## [Unreleased]\n\n### 破坏性变化\n\n- `a` 改名为 `b`，见 [升级](docs/UPGRADING.md#a-改名)。\n  - 子项不单独要求链接。\n- `c` 删除（[迁移](./docs/UPGRADING.md#c)）。\n\n### 新增\n\n- 新功能，没有链接。\n";
    assert_eq!(changelog::check(linked), Vec::<String>::new());
}

#[test]
fn a_breaking_change_without_an_upgrading_anchor_fails() {
    let source = "# Changelog\n\n### 破坏性变化\n\n- 没有链接。\n- 只链到文件 [升级](docs/UPGRADING.md)。\n- 链到别处 [设计](docs/DESIGN.md#x)。\n\n## [0.0.1]\n\n### 破坏性变化\n\n- 旧版本同样检查。\n";
    let found = changelog::check(source);
    assert_eq!(
        found,
        vec![
            "CHANGELOG.md:5: a 破坏性变化 entry has no link to docs/UPGRADING.md#<anchor>",
            "CHANGELOG.md:6: a 破坏性变化 entry has no link to docs/UPGRADING.md#<anchor>",
            "CHANGELOG.md:7: a 破坏性变化 entry has no link to docs/UPGRADING.md#<anchor>",
            "CHANGELOG.md:13: a 破坏性变化 entry has no link to docs/UPGRADING.md#<anchor>",
        ]
    );
}

#[test]
fn an_entry_outside_breaking_changes_that_asks_for_code_changes_links_upgrading() {
    let source = "# Changelog\n\n## [Unreleased]\n\n### 新增\n\n- 新外观，应用自建页面要自己调用 `.button()`。\n- 已有表需手工建立索引，见 [升级](docs/UPGRADING.md#index)。\n- Fly 页面改用新组件。\n\n### 修复\n\n- 按原文匹配的代码改按 variant 判断。\n";
    assert_eq!(
        changelog::check(source),
        [
            "CHANGELOG.md:7: an entry outside 破坏性变化 asks applications to change code (`要自己`) but has no link to docs/UPGRADING.md#<anchor>; add an UPGRADING section and link it, or move the entry to 破坏性变化",
            "CHANGELOG.md:13: an entry outside 破坏性变化 asks applications to change code (`的代码改`) but has no link to docs/UPGRADING.md#<anchor>; add an UPGRADING section and link it, or move the entry to 破坏性变化",
        ]
    );
}

/// 条目按字母、数字与汉字计数，行内代码与子项计入，链接地址不计；超过段落上限的条目失败。
#[test]
fn a_changelog_entry_over_the_paragraph_limit_fails() {
    let limit = super::super::paragraph_length::LIMIT;
    let within = format!(
        "## [Unreleased]\n\n### 新增\n\n- {}`{}`[链接](docs/{}.md)，。\n  - {}\n",
        "字".repeat(limit - 20),
        "a".repeat(10),
        "b".repeat(limit),
        "子".repeat(8)
    );
    assert_eq!(changelog::check(&within), Vec::<String>::new());
    let over = format!(
        "## [Unreleased]\n\n### 修复\n\n- 短条目。\n- {}\n",
        "字".repeat(limit + 1)
    );
    assert_eq!(
        changelog::check(&over),
        [format!("CHANGELOG.md:6: an entry of {} characters, inline code included; keep entries within {limit}: one conclusion and a link, with the names and steps in the linked docs/UPGRADING.md#<anchor> section", limit + 1)]
    );
}

/// rebase 拼接的残片：条目中间的列表标记、同一分节里重复或整条被另一条包含；不同分节或不同版本的同文条目不算。
#[test]
fn a_spliced_or_repeated_changelog_entry_fails() {
    let source = "## [Unreleased]\n\n### 变更\n\n- 复查按会话错开，- relay 按收件人并发投递。\n- relay 按收件人并发投递。\n- 复查按会话错开。\n- 复查按会话错开。\n\n### 修复\n\n- relay 按收件人并发投递。\n\n## [0.0.1]\n\n### 变更\n\n- 复查按会话错开。\n";
    assert_eq!(
        changelog::check(source),
        [
            "CHANGELOG.md:5: an entry continues with the list marker `，-` mid-line, the leftover of two entries spliced together; keep each entry on its own line and delete the duplicate",
            "CHANGELOG.md:5: contains the whole entry at CHANGELOG.md:6 of the same section; delete the copied part",
            "CHANGELOG.md:5: contains the whole entry at CHANGELOG.md:7 of the same section; delete the copied part",
            "CHANGELOG.md:5: contains the whole entry at CHANGELOG.md:8 of the same section; delete the copied part",
            "CHANGELOG.md:8: repeats the entry at CHANGELOG.md:7 in the same section; keep one of them",
        ]
    );
}

#[test]
fn every_upgrading_section_names_the_commits_that_introduced_it() {
    let source = "# 升级指南\n\n说明：[a](#a)、[b](#b)、[c](#c)、[d](#d)。\n\n## a\n\n引入提交：`0123abcd`（2026-10-03）\n\n```rust\n## not a heading\n```\n\n## b\n\n引入提交：`0123abcd`（2026-10-03）、`fedc9876`（2026-10-06）\n\n正文。\n\n## c\n\n引入提交：`0123abcd`（2026-10-03）、Unreleased\n\n## d\n\n引入提交：Unreleased\n";
    let all = BTreeSet::from(["c".to_owned(), "d".to_owned()]);
    assert_eq!(upgrading::check(source, &all), Vec::<String>::new());
    assert_eq!(
        upgrading::check(source, &BTreeSet::new()),
        [
            "docs/UPGRADING.md:19: section `c` lists Unreleased but no 破坏性变化 entry under [Unreleased] in CHANGELOG.md links to this section; link it there, or replace Unreleased with the commit as `<8 hex>`（YYYY-MM-DD）",
            "docs/UPGRADING.md:23: section `d` lists Unreleased but no 破坏性变化 entry under [Unreleased] in CHANGELOG.md links to this section; link it there, or replace Unreleased with the commit as `<8 hex>`（YYYY-MM-DD）",
        ]
    );
}

/// 一轮里每个提交都带着自己的 `Unreleased` 单独检出，收尾提交才回填；放行只看 CHANGELOG 有没有对应条目。
#[test]
fn unreleased_passes_only_for_sections_linked_from_the_unreleased_breaking_changes() {
    let changelog = "# Changelog\n\n## [Unreleased]\n\n### 破坏性变化\n\n- `a` 改名，见 [升级](docs/UPGRADING.md#c)。\n\n### 新增\n\n- 链接不算 [d](docs/UPGRADING.md#d)。\n\n## [0.0.1]\n\n### 破坏性变化\n\n- 旧版本 [e](./docs/UPGRADING.md#e)。\n";
    let unreleased = changelog::unreleased_anchors(changelog);
    assert_eq!(unreleased, BTreeSet::from(["c".to_owned()]));
    let source = "# 升级指南\n\n[c](#c)、[d](#d)、[e](#e)\n\n## c\n\n引入提交：Unreleased\n\n## d\n\n引入提交：Unreleased\n\n## e\n\n引入提交：`0123abcd`（2026-10-03）、Unreleased\n";
    assert_eq!(
        upgrading::check(source, &unreleased),
        [
            "docs/UPGRADING.md:9: section `d` lists Unreleased but no 破坏性变化 entry under [Unreleased] in CHANGELOG.md links to this section; link it there, or replace Unreleased with the commit as `<8 hex>`（YYYY-MM-DD）",
            "docs/UPGRADING.md:13: section `e` lists Unreleased but no 破坏性变化 entry under [Unreleased] in CHANGELOG.md links to this section; link it there, or replace Unreleased with the commit as `<8 hex>`（YYYY-MM-DD）",
        ]
    );
}

#[test]
fn an_upgrading_section_without_a_well_formed_commit_line_fails() {
    let source = "## a\n\n正文先出现。\n\n## b\n\n引入提交：`0123ABCD`（2026-10-03）\n\n## c\n\n引入提交：`0123abcd`（2026-10）\n\n## d\n";
    assert_eq!(
        upgrading::check(source, &BTreeSet::new()),
        vec![
            "docs/UPGRADING.md:1: section `a` must open with a 引入提交： paragraph",
            "docs/UPGRADING.md:5: section `b` lists ``0123ABCD`（2026-10-03）`; write each commit as `<8 hex>`（YYYY-MM-DD） or Unreleased",
            "docs/UPGRADING.md:9: section `c` lists ``0123abcd`（2026-10）`; write each commit as `<8 hex>`（YYYY-MM-DD） or Unreleased",
            "docs/UPGRADING.md:13: section `d` has no 引入提交： paragraph",
            "docs/UPGRADING.md:1: section `a` is missing from the table of contents before the first section",
            "docs/UPGRADING.md:5: section `b` is missing from the table of contents before the first section",
            "docs/UPGRADING.md:9: section `c` is missing from the table of contents before the first section",
            "docs/UPGRADING.md:13: section `d` is missing from the table of contents before the first section",
        ]
    );
}

#[test]
fn every_upgrading_section_is_listed_in_the_table_of_contents() {
    let source = "# 升级指南\n\n| 主题 | 小节 |\n|---|---|\n| x | [a](#a) |\n\n## a\n\n引入提交：`0123abcd`（2026-10-03）\n\n## b\n\n引入提交：`0123abcd`（2026-10-03）\n\n见 [b](#b)。\n";
    assert_eq!(
        upgrading::check(source, &BTreeSet::new()),
        ["docs/UPGRADING.md:11: section `b` is missing from the table of contents before the first section"]
    );
}

const PREREQUISITES: &str ="# 贡献\n\n## 前置工具\n\n| 工具 | 用于 |\n|---|---|\n| rustup | 全部 |\n| vp（Vite+） | browser |\n| docker、kubectl | release |\n\n## 其他\n\n| 工具 | x |\n|---|---|\n| stdagent | y |\n";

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
