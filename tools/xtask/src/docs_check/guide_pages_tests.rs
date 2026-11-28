use super::guide_pages::{
    index_order, index_titles, names_and_numbers, nav_order, page_shape, run,
};
use super::Tracked;

const PAGE: &str = "# 后台任务\n\n本篇做一个后台任务。\n\n## 写代码\n\n新建 `Cargo.toml`：\n\n```toml\n[package]\nname = \"guide-tasks\"\n```\n\n## 验证\n\n```bash exec\ncurl http://127.0.0.1:8080/\n```\n\n## 参考\n\n见规格。\n";
const PAGE_PATH: &str = "docs/guide/04-tasks.md";

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn a_page_in_the_fixed_shape_passes() {
    assert_eq!(page_shape(PAGE_PATH, PAGE), Vec::<String>::new());
}

#[test]
fn a_long_opening_paragraph_fails() {
    let three = PAGE.replace("本篇做一个后台任务。", "第一句。第二句。第三句。");
    let found = page_shape(PAGE_PATH, &three);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("docs/guide/04-tasks.md:3: the opening paragraph has 3 sentences"),
        "{found:?}"
    );
    let long = PAGE.replace("本篇做一个后台任务。", &"字".repeat(121));
    assert!(page_shape(PAGE_PATH, &long)[0].contains("1 sentences and 121 characters"));
    let missing = PAGE.replace("本篇做一个后台任务。\n\n", "");
    assert!(page_shape(PAGE_PATH, &missing)[0]
        .contains("start with a `# ` title followed by one short paragraph"));
}

#[test]
fn prose_paragraphs_over_the_limit_fail() {
    let long = PAGE.replace("见规格。", &"字".repeat(301));
    let found = page_shape(PAGE_PATH, &long);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("a paragraph of 301 characters"),
        "{found:?}"
    );
    let cells = "字".repeat(200);
    let table = PAGE.replace(
        "见规格。",
        &format!("| 键 | 说明 |\n|---|---|\n| a | {cells} |\n| b | {cells} |\n"),
    );
    assert_eq!(page_shape(PAGE_PATH, &table), Vec::<String>::new());
}

#[test]
fn the_first_block_must_be_project_code_before_the_second_section() {
    let text = PAGE.replace("```toml\n[package]", "```text\n[package]");
    let found = page_shape(PAGE_PATH, &text);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("the first code block must be"),
        "{found:?}"
    );
    let late = PAGE.replace("## 写代码\n\n新建", "## 写代码\n\n## 准备\n\n新建");
    assert!(page_shape(PAGE_PATH, &late)[0].contains("the first code block must be"));
}

#[test]
fn a_mermaid_diagram_may_precede_the_project_code() {
    let diagram = PAGE.replace(
        "## 写代码\n\n",
        "## 写代码\n\n```mermaid\nflowchart TB\n    a --> b\n```\n\n",
    );
    assert_eq!(page_shape(PAGE_PATH, &diagram), Vec::<String>::new());
    let diagram_only = diagram.replace("```toml\n[package]", "```text\n[package]");
    assert!(page_shape(PAGE_PATH, &diagram_only)[0].contains("the first code block must be"));
}

#[test]
fn exactly_one_verify_section_with_an_exec_block_is_required() {
    let none = page_shape(PAGE_PATH, &PAGE.replace("## 验证", "## 试一试"));
    assert_eq!(
        none,
        ["docs/guide/04-tasks.md has 0 `## 验证` sections; write exactly one"]
    );
    let twice = page_shape(
        PAGE_PATH,
        &format!("{PAGE}\n## 验证\n\n```bash exec\ntrue\n```\n"),
    );
    assert_eq!(
        twice,
        ["docs/guide/04-tasks.md has 2 `## 验证` sections; write exactly one"]
    );
    let plain = page_shape(PAGE_PATH, &PAGE.replace("```bash exec", "```bash"));
    assert_eq!(plain, ["docs/guide/04-tasks.md:14: `## 验证` needs at least one ```bash exec block so guide-check runs it"]);
    let long = format!("{PAGE}{}", "x\n".repeat(400));
    assert!(page_shape(PAGE_PATH, &long)[0].contains("lines besides the running demos; split it"));
}

#[test]
fn a_running_demo_block_does_not_count_toward_the_page_limit() {
    let body = "fn demo() {}\n".repeat(400);
    let demo = format!(
        "{PAGE}## 在线运行\n\n正文。\n\n<!-- 不编译：摘自 examples/site/src/demos/backend_task.rs -->\n```rust,ignore demo=task/doc-stats\n{body}```\n"
    );
    assert_eq!(page_shape(PAGE_PATH, &demo), Vec::<String>::new());
    let plain = demo.replace("rust,ignore demo=task/doc-stats", "rust,ignore");
    assert!(page_shape(PAGE_PATH, &plain)[0].contains("lines besides the running demos"));
}

#[test]
fn badly_named_files_are_reported_and_the_index_and_troubleshooting_are_allowed() {
    let found = names_and_numbers(&names(&[
        "01-start.md",
        "README.md",
        "troubleshooting.md",
        "notes.md",
        "2-http.md",
        "03-Web.md",
        "04-.md",
        "image.png",
    ]));
    let reported: Vec<&str> = found
        .iter()
        .map(|failure| failure.split(':').next().unwrap())
        .collect();
    assert_eq!(
        reported,
        [
            "docs/guide/notes.md",
            "docs/guide/2-http.md",
            "docs/guide/03-Web.md",
            "docs/guide/04-.md"
        ]
    );
}

#[test]
fn the_index_must_list_every_page_in_order() {
    let expected = names(&["01-start.md", "02-http.md", "troubleshooting.md"]);
    let index = "# 教程\n\n1. [起点](01-start.md)\n2. [HTTP](./02-http.md#写代码)\n\n[排查](troubleshooting.md)、[索引](README.md)、[规格](../SPEC.md)\n";
    assert!(index_order("docs/guide/README.md", index, &expected).is_empty());
    let swapped = "1. [HTTP](02-http.md)\n2. [起点](01-start.md)\n3. [排查](troubleshooting.md)\n";
    assert_eq!(
        index_order("docs/guide/README.md", swapped, &expected),
        ["docs/guide/README.md lists [02-http.md, 01-start.md, troubleshooting.md] but the guide pages in order are [01-start.md, 02-http.md, troubleshooting.md]; keep its lists in sync with the tutorial group order in examples/site/config/nav.toml"]
    );
    let missing = "1. [起点](01-start.md)\n2. [排查](troubleshooting.md)\n";
    assert_eq!(
        index_order("docs/guide/README.md", missing, &expected).len(),
        1
    );
}

#[test]
fn the_repository_rule_reports_gaps_and_a_missing_index() {
    let gap = "docs/guide/03-cron.md is numbered 03 but the next guide page must be 02; renumber the pages under docs/guide/ without gaps";
    let pages = [
        ("docs/guide/01-start.md", PAGE),
        ("docs/guide/03-cron.md", PAGE),
    ];
    assert_eq!(
        repository(&pages),
        [
            gap,
            "docs/guide/README.md is missing; it lists every guide page in order"
        ]
    );
    let index = ("docs/guide/README.md", "1. [后台任务](01-start.md)\n");
    assert_eq!(repository(&[pages[0], pages[1], index]), [gap]);
    assert!(repository(&[pages[0], index]).is_empty());
    let renamed = ("docs/guide/README.md", "1. [起点](01-start.md)\n");
    assert_eq!(
        repository(&[pages[0], renamed]),
        ["docs/guide/README.md:1: the listed link to 01-start.md reads `起点` but the page title is `后台任务`; write the title or the part before its colon"]
    );
}

#[test]
fn numbered_index_links_read_the_page_title_and_troubleshooting_stays_unnumbered() {
    let titles = vec![
        (
            "06-residents.md".to_owned(),
            "Resident：有状态房间".to_owned(),
        ),
        (
            "15-tls-grpc.md".to_owned(),
            "TLS、HTTP/2 与 gRPC".to_owned(),
        ),
        ("troubleshooting.md".to_owned(), "排查".to_owned()),
    ];
    let good = "1. [Resident](06-residents.md)：房间\n2. [TLS、HTTP/2 与 gRPC](15-tls-grpc.md)：证书\n\n按现象查原因见 [排查](troubleshooting.md)，表格里另写 [Resident 的重建](06-residents.md#重建)。\n";
    assert!(index_titles("docs/guide/README.md", good, &titles).is_empty());
    let bad = "1. [Resident](06-residents.md)\n2. [TLS 与 gRPC](15-tls-grpc.md)\n3. [排查](troubleshooting.md)\n";
    assert_eq!(
        index_titles("docs/guide/README.md", bad, &titles),
        [
            "docs/guide/README.md:2: the listed link to 15-tls-grpc.md reads `TLS 与 gRPC` but the page title is `TLS、HTTP/2 与 gRPC`; write the title or the part before its colon",
            "docs/guide/README.md:3: troubleshooting.md is not a numbered page; link it after the lists",
        ]
    );
    let bullets = "- [Resident](06-residents.md)\n- [TLS 与 gRPC](15-tls-grpc.md)\n";
    assert_eq!(
        index_titles("docs/guide/README.md", bullets, &titles).len(),
        1
    );
}

#[test]
fn the_index_order_follows_the_tutorial_groups_of_the_site_nav() {
    let nav = "[[section]]\nkey = \"concepts\"\n[[section.group]]\npages = [{ path = \"docs/MODEL.md\" }]\n\n[[section]]\nkey = \"tutorial\"\n[[section.group]]\npages = [{ path = \"docs/guide/02-http.md\" }, { path = \"plugins/livecell/fly/docs/FLY-GUIDE.md\" }]\n[[section.group]]\npages = [{ path = \"docs/guide/01-start.md\" }]\n";
    assert_eq!(
        nav_order(nav).unwrap(),
        names(&["02-http.md", "01-start.md"])
    );
}

fn repository(files: &[(&str, &str)]) -> Vec<String> {
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    run(directory.path(), &tracked).unwrap()
}
