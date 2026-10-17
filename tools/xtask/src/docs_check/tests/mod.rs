use super::slug::{slug, Slugger};
use super::{check, features, links, patches, Tracked};
use std::collections::BTreeSet;
use tempfile::TempDir;

mod naming;
mod references;
mod structure;

fn repository(files: &[(&str, &str)]) -> (TempDir, Tracked) {
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_string()));
    (directory, tracked)
}

fn failures(files: &[(&str, &str)]) -> Vec<String> {
    let (directory, tracked) = repository(files);
    check(directory.path(), &tracked, &BTreeSet::new()).unwrap()
}

const ROOT_MANIFEST: &str = "[workspace]\nmembers = []\n\n[patch.crates-io]\nsqlx-core = { path = \"third_party/sqlx-core\" }\n";
const QUICK_START: &str =
    "[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n";

fn readme(patched: &[&str], rows: &[&str]) -> String {
    readme_with(QUICK_START, patched, rows)
}

fn readme_with(quick_start: &str, patched: &[&str], rows: &[&str]) -> String {
    let fence: String = patched
        .iter()
        .map(|name| format!("{name} = {{ git = \"https://github.com/StringKe/kxed.git\" }}\n"))
        .collect();
    let table: String = rows
        .iter()
        .map(|name| format!("| `{name}` | 0.1 | fix |\n"))
        .collect();
    format!("# kxed\n\n## 快速开始\n\n```toml\n{quick_start}```\n\n## 依赖补丁\n\n```toml\n[patch.crates-io]\n{fence}```\n\n| crate | 版本 | 修复 |\n|---|---|---|\n{table}\n## 其他\n\n| `extra` | x | y |\n|---|---|---|\n")
}

#[test]
fn the_patch_section_block_must_match_the_root_manifest() {
    assert_eq!(
        patches::check(ROOT_MANIFEST, &readme(&["sqlx-core"], &["sqlx-core"])),
        Vec::<String>::new()
    );
    let missing = patches::check(ROOT_MANIFEST, &readme(&[], &["sqlx-core"]));
    assert_eq!(missing.len(), 1, "{missing:#?}");
    assert!(missing[0].contains("omits `sqlx-core`"), "{missing:#?}");
    let extra = patches::check(
        ROOT_MANIFEST,
        &readme(&["fred", "sqlx-core"], &["sqlx-core"]),
    );
    assert!(
        extra.iter().any(|line| line.contains("lists `fred`")),
        "{extra:#?}"
    );
    let absent = readme(&["sqlx-core"], &["sqlx-core"]).replace("```toml\n[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n", "");
    assert_eq!(
        patches::check(ROOT_MANIFEST, &absent),
        vec!["README.md section 依赖补丁 has no toml code block with [patch.crates-io]"]
    );
}

#[test]
fn the_quick_start_must_not_carry_a_patch_table() {
    let patched_quick_start = format!("{QUICK_START}\n[patch.crates-io]\nsqlx-core = {{ git = \"https://github.com/StringKe/kxed.git\" }}\n");
    let found = patches::check(
        ROOT_MANIFEST,
        &readme_with(&patched_quick_start, &["sqlx-core"], &["sqlx-core"]),
    );
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].starts_with("README.md:5: section 快速开始 must not carry"),
        "{found:#?}"
    );
}

#[test]
fn the_patch_table_must_have_a_row_for_every_patched_crate() {
    let found = patches::check(ROOT_MANIFEST, &readme(&["sqlx-core"], &["fred"]));
    assert_eq!(
        found,
        vec!["README.md section 依赖补丁 has no row for patched crate `sqlx-core`"]
    );
}

/// fred 与 chitchat 改名为直接依赖后仍在表格里说明修复内容，表格多出的行不是错误。
#[test]
fn rows_for_crates_outside_the_patch_table_are_allowed() {
    let found = patches::check(
        ROOT_MANIFEST,
        &readme(&["sqlx-core"], &["chitchat", "fred", "sqlx-core"]),
    );
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_patch_entry_must_point_at_the_kxed_repository() {
    let wrong = readme(&["sqlx-core"], &["sqlx-core"]).replacen(
        "sqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }",
        "sqlx-core = \"0.9\"",
        1,
    );
    let found = patches::check(ROOT_MANIFEST, &wrong);
    assert!(
        found
            .iter()
            .any(|line| line.contains("`sqlx-core` must be")),
        "{found:#?}"
    );
}

#[test]
fn documented_feature_names_must_exist() {
    let known = BTreeSet::from(["task-postgres".to_owned(), "storage-sqlite".to_owned()]);
    let prose = "选择 `task-sqlite` 或 `task-postgres` feature。\n\n`task-kv` 轮次与 `storage-sqlite`，`task-*` 与 `storage-*` feature。\n";
    assert_eq!(
        features::check("a.md", prose, &known),
        vec!["a.md:1: unknown feature task-sqlite"]
    );
    let fence = "\n```toml\n[dependencies]\nkxed = { version = \"0.1\", features = [\"nope\", \"dep:x\", \"a/b\"] }\n```\n";
    assert_eq!(
        features::check("b.md", fence, &known),
        vec!["b.md:2: unknown feature nope"]
    );
    assert_eq!(
        features::check("c.md", "```toml\nnot = [valid\n```\n", &known),
        Vec::<String>::new()
    );
}

#[test]
fn headings_slug_like_github() {
    assert_eq!(slug("3.8 实例放置与单实例基线"), "38-实例放置与单实例基线");
    assert_eq!(slug("主题 token"), "主题-token");
    assert_eq!(slug("13. 生命周期"), "13-生命周期");
    assert_eq!(slug("「本地门禁」，说明。"), "本地门禁说明");
    assert_eq!(slug("Run `cargo xtask` now"), "run-cargo-xtask-now");
    let mut slugger = Slugger::default();
    assert_eq!(slugger.anchor("示例"), "示例");
    assert_eq!(slugger.anchor("示例"), "示例-1");
    assert_eq!(slugger.anchor("示例"), "示例-2");
}

#[test]
fn links_inside_code_are_not_links() {
    let source = "`[x](missing.md)`\n\n```text\n[y](missing.md)\n```\n\n[z](real.md)\n";
    let outline = links::outline(source);
    let targets: Vec<&str> = outline
        .links
        .iter()
        .map(|link| link.target.as_str())
        .collect();
    assert_eq!(targets, vec!["real.md"]);
    assert_eq!(outline.links[0].line, 7);
}

#[test]
fn relative_links_and_anchors_must_resolve() {
    let guide = "# 指南\n\n## 3.8 实例放置\n\n<a id=\"pinned\"></a>\n";
    let readme = "[ok](docs/guide/01-start.md#38-实例放置)\n\
        [encoded](docs/guide/01-start.md#38-%E5%AE%9E%E4%BE%8B%E6%94%BE%E7%BD%AE)\n\
        [html](docs/guide/01-start.md#pinned)\n\
        [dir](docs/)\n\
        [line](src/lib.rs#L10)\n\
        [web](https://example.com/missing.md)\n\
        [self](#readme)\n\
        [broken](docs/MISSING.md)\n\
        [anchor](docs/guide/01-start.md#missing)\n\
        [escape](../outside.md)\n\n# Readme\n";
    let found: Vec<String> = failures(&[
        ("README.md", readme),
        ("docs/guide/01-start.md", guide),
        ("src/lib.rs", "fn main() {}\n"),
    ])
    .into_iter()
    .filter(|line| line.contains(": links to "))
    .collect();
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(
        found[0].starts_with("README.md:8:") && found[0].contains("docs/MISSING.md does not exist")
    );
    assert!(
        found[1].starts_with("README.md:9:") && found[1].contains("no heading or id `missing`")
    );
    assert!(found[2].starts_with("README.md:10:") && found[2].contains("leaves the repository"));
}

const TREE: &str = "# Layout\n\n```text layout\ncrates/kxed/src/\n  app/           App\n  lib.rs         exports\n  topology.rs    topology\n```\n";

fn layout_repository(layout: &str) -> Vec<String> {
    failures(&[
        ("docs/LAYOUT.md", layout),
        ("crates/kxed/src/app/mod.rs", ""),
        ("crates/kxed/src/lib.rs", ""),
        ("crates/kxed/src/topology.rs", ""),
        ("benchmark/README.md", ""),
        ("benchmark/src/bin/gates/main.rs", ""),
        ("benchmark/src/bin/node/main.rs", ""),
        ("benchmark/src/lib.rs", ""),
    ])
}

#[test]
fn a_complete_layout_tree_passes() {
    assert_eq!(layout_repository(TREE), Vec::<String>::new());
    let benchmark = "```text layout\nbenchmark/  bench\n  README.md   entry\n  src/        library\n    bin/      binaries\n      gates/  gate\n      node/   node\ndocs/       docs\ncrates/     crates\n```\n";
    let found = layout_repository(benchmark);
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn layout_entries_must_exist_with_the_listed_kind() {
    let tree = TREE.replace("  topology.rs    topology\n", "  topology.rs    topology\n  gone.rs        removed\n  lib.rs/        wrong\n  app            wrong\n");
    let found = layout_repository(&tree);
    assert!(
        found
            .iter()
            .any(|line| line
                == "docs/LAYOUT.md:8 lists crates/kxed/src/gone.rs but it does not exist"),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|line| line
                .contains("lists crates/kxed/src/lib.rs/ as a directory but it is a file")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|line| line.contains("lists crates/kxed/src/app as a file but it is a directory")),
        "{found:#?}"
    );
}

#[test]
fn layout_trees_must_list_every_directory_and_rust_file() {
    let found = layout_repository(&TREE.replace("  topology.rs    topology\n", ""));
    assert_eq!(
        found,
        vec!["docs/LAYOUT.md:6 crates/kxed/src/ omits crates/kxed/src/topology.rs"]
    );
    let found = layout_repository(&TREE.replace("  app/           App\n", ""));
    assert_eq!(
        found,
        vec!["docs/LAYOUT.md:4 crates/kxed/src/ omits crates/kxed/src/app/"]
    );
    let partial = "```text layout\nbenchmark/   bench\n  src/bin/   binaries\n    gates/   gate\ncrates/      crates\ndocs/        docs\n```\n";
    let found = layout_repository(partial);
    assert_eq!(
        found,
        vec!["docs/LAYOUT.md:3 benchmark/src/bin/ omits benchmark/src/bin/node/"]
    );
    let rooted = "```text layout\ncrates/   crates\n```\n";
    let found = layout_repository(rooted);
    assert!(
        found
            .iter()
            .any(|line| line.ends_with("the repository root omits benchmark/")),
        "{found:#?}"
    );
}

#[test]
fn plain_text_blocks_are_not_layout_contracts() {
    let found = layout_repository("```text\nmissing/   not checked\n```\n");
    assert_eq!(found, Vec::<String>::new());
}
