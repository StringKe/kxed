use super::{manifest, parse::parse};
use std::path::Path;

const CARGO: &str = "`Cargo.toml` 的完整内容是：\n\n```toml\n[package]\nname = \"demo\"\n\n[dependencies]\nkxed = \"0.1\"\n```\n";

fn guide(rest: &str) -> String {
    format!("{CARGO}\n`src/main.rs`：\n\n```rust\nfn main() {{}}\n```\n\n{rest}")
}

fn error(markdown: &str) -> String {
    format!("{:#}", parse(markdown).unwrap_err())
}

#[test]
fn create_then_append_concatenates_and_full_content_replaces() {
    let markdown = guide(
        "新建 `src/a.rs`：\n\n```rust\nfn a() {}\n```\n\n在 `src/a.rs` 末尾追加两行：\n\n```rust\nfn b() {}\n```\n\n到这一步 `src/main.rs` 的完整内容是：\n\n```rust\nmod a;\nfn main() {}\n```\n",
    );
    let files = parse(&markdown).unwrap();
    assert_eq!(files["src/a.rs"], "fn a() {}\n\nfn b() {}\n");
    assert_eq!(files["src/main.rs"], "mod a;\nfn main() {}\n");
    assert!(files["Cargo.toml"].contains("kxed = \"0.1\""));
}

#[test]
fn unattributed_snippets_and_superseded_fragments_are_skipped() {
    let markdown = guide(
        "路由闭包补上一条：\n\n```rust\n.route(\"/\", get(index))\n```\n\n`src/main.rs` 加模块声明：\n\n```rust\nmod x;\n```\n\n```rust\n.route(\"/x\", get(x))\n```\n\n```bash\ncargo run\n```\n\n```rust\nfn loose() {}\n```\n\n到这一步 `src/main.rs` 的完整内容是：\n\n```rust\nfn main() {}\n```\n",
    );
    let files = parse(&markdown).unwrap();
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(names, ["Cargo.toml", "src/main.rs"]);
    assert_eq!(files["src/main.rs"], "fn main() {}\n");
}

#[test]
fn only_self_consistent_intermediate_sections_become_projects() {
    let markdown = format!(
        "## 1. 起点\n\n{CARGO}\n`src/main.rs`：\n\n```rust\nfn main() {{}}\n```\n\n## 2. 模块\n\n新建 `src/a.rs`：\n\n```rust\nfn a() {{}}\n```\n\n## 3. 接上\n\n到这一步 `src/main.rs` 的完整内容是：\n\n```rust\nmod a;\nfn main() {{}}\n```\n\n## 4. 结束\n\n完。\n"
    );
    let (last, sections) = super::parse::parse_sections(&markdown).unwrap();
    assert_eq!(last["src/main.rs"], "mod a;\nfn main() {}\n");
    let headings: Vec<&str> = sections
        .iter()
        .map(|section| section.heading.as_str())
        .collect();
    assert_eq!(headings, ["1. 起点"]);
    let names: Vec<&str> = sections[0].files.keys().map(String::as_str).collect();
    assert_eq!(names, ["Cargo.toml", "src/main.rs"]);
}

#[test]
fn a_heading_that_names_a_file_gives_its_full_content() {
    let markdown = guide("## 2. assets/app.css\n\n```css\n.a {}\n```\n");
    assert_eq!(parse(&markdown).unwrap()["assets/app.css"], ".a {}\n");
}

#[test]
fn an_unknown_file_marker_fails_with_its_line_number() {
    let markdown = guide("把 `src/main.rs` 改成：\n\n```rust\nfn main() {}\n```\n");
    let message = error(&markdown);
    assert!(message.contains("line 17"), "{message}");
    assert!(message.contains("unrecognized file marker"), "{message}");
}

#[test]
fn appending_to_a_file_that_was_never_created_fails() {
    let markdown = guide("在 `src/a.rs` 末尾追加：\n\n```rust\nfn a() {}\n```\n");
    let message = error(&markdown);
    assert!(message.contains("before it is created"), "{message}");
}

#[test]
fn creating_the_same_file_twice_fails() {
    let block = "新建 `src/a.rs`：\n\n```rust\nfn a() {}\n```\n\n";
    let message = error(&guide(&block.repeat(2)));
    assert!(message.contains("created a second time"), "{message}");
}

#[test]
fn a_fragment_without_later_full_content_fails() {
    let markdown = guide("`src/main.rs` 加模块声明：\n\n```rust\nmod a;\n```\n");
    let message = error(&markdown);
    assert!(
        message.contains("never followed by its complete content"),
        "{message}"
    );
}

#[test]
fn a_source_file_missing_from_the_module_tree_fails() {
    let markdown = guide("新建 `src/a.rs`：\n\n```rust\nfn a() {}\n```\n");
    let message = error(&markdown);
    assert!(message.contains("mod a;"), "{message}");
}

#[test]
fn a_block_right_after_a_file_block_needs_its_own_marker() {
    let message = error(&guide("```rust\nfn extra() {}\n```\n"));
    assert!(message.contains("without its own file marker"), "{message}");
}

#[test]
fn an_unclosed_code_block_fails() {
    let message = error(&guide("新建 `src/a.rs`：\n\n```rust\nfn open() {}\n"));
    assert!(message.contains("never closed"), "{message}");
}

/// 真实教程在 xtask-test 里就要能解析，句式漂移不必等到编译步才暴露。
#[test]
fn both_repository_guides_parse_into_complete_projects() {
    let root = crate::support::workspace_root();
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let guide = parse(&read("docs/GUIDE.md")).unwrap();
    let names: Vec<&str> = guide.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Cargo.toml",
            "config/server.toml",
            "src/jobs.rs",
            "src/main.rs",
            "src/rooms.rs",
            "src/web.rs",
            "src/ws.rs"
        ]
    );
    let fly = parse(&read("docs/FLY-GUIDE.md")).unwrap();
    let names: Vec<&str> = fly.keys().map(String::as_str).collect();
    assert_eq!(names, ["Cargo.toml", "assets/app.css", "src/main.rs"]);
}

#[test]
fn the_kxed_dependency_becomes_a_path_dependency_that_keeps_its_features() {
    let root = Path::new("/repo");
    let kxed = root.join("crates/kxed");
    let plain = manifest::rewrite("[dependencies]\nkxed = \"0.1\"\n", &kxed, "", root).unwrap();
    assert!(
        plain.contains("kxed = { path = \"/repo/crates/kxed\" }\n"),
        "{plain}"
    );
    assert!(plain.contains("\n[workspace]\n"), "{plain}");
    let featured = "[dependencies]\nkxed = { version = \"0.1\", features = [\"livecell-fly\"] }\n";
    let featured = manifest::rewrite(featured, &kxed, "", root).unwrap();
    assert!(
        featured.contains("kxed = { path = \"/repo/crates/kxed\", features = [\"livecell-fly\"] }"),
        "{featured}"
    );
    assert!(manifest::rewrite("[dependencies]\nserde = \"1\"\n", &kxed, "", root).is_err());
}

#[test]
fn root_patch_and_profile_sections_are_carried_over_with_absolute_paths() {
    let root = Path::new("/repo");
    let root_manifest = "[workspace]\nmembers = []\n\n# why\n[patch.crates-io]\nfred = { path = \"third_party/fred\" }\n\n[profile.dev]\ndebug = false\n";
    let rewritten = manifest::rewrite(
        "[dependencies]\nkxed = \"0.1\"\n",
        &root.join("crates/kxed"),
        root_manifest,
        root,
    )
    .unwrap();
    assert!(
        rewritten.contains("[patch.crates-io]\nfred = { path = \"/repo/third_party/fred\" }"),
        "{rewritten}"
    );
    assert!(
        rewritten.contains("[profile.dev]\ndebug = false"),
        "{rewritten}"
    );
    assert!(!rewritten.contains("members"), "{rewritten}");
    assert!(!rewritten.contains("# why"), "{rewritten}");
}

#[test]
fn files_the_guide_no_longer_produces_are_removed_and_the_rest_kept() {
    let project = tempfile::tempdir().unwrap();
    let keep = project.path().join("src/main.rs");
    let stale = project.path().join("src/old/gone.rs");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&keep, "fn main() {}\n").unwrap();
    std::fs::write(&stale, "fn gone() {}\n").unwrap();
    let wanted = std::collections::BTreeSet::from([keep.clone()]);
    super::remove_stale(project.path(), &wanted).unwrap();
    assert!(keep.is_file());
    assert!(!stale.exists());
    assert!(!project.path().join("src/old").exists());
}
