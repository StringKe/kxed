use super::{render, Linker, PartNames, Rendered, SPLIT_BYTES};
use crate::library::links::{Anchors, Routes};
use std::collections::HashSet;

fn page(source: &str) -> Rendered {
    named(source, &PartNames::new())
}

fn named(source: &str, names: &PartNames) -> Rendered {
    let routes: Routes = [(
        "docs/guide/02-http.md".to_owned(),
        "/docs/guide/http".to_owned(),
    )]
    .into();
    let anchors = Anchors::new();
    let generated = HashSet::new();
    let linker = Linker {
        routes: &routes,
        generated: &generated,
        repository: "https://github.com/o/r",
        anchors: &anchors,
    };
    render(
        "docs/guide/01-start.md",
        "/docs/guide/01-start",
        source,
        &linker,
        names,
    )
}

fn long(sections: &str) -> String {
    format!("{sections}\n\n{}", "填充。\n\n".repeat(SPLIT_BYTES / 10))
}

#[test]
fn headings_get_github_ids_and_the_outline_skips_the_title() {
    let rendered = page("# 上手\n\n## 配置 `server.http`\n\n### 验证\n\n## 验证\n");
    assert_eq!(rendered.title.as_deref(), Some("上手"));
    let ids: Vec<_> = rendered
        .head
        .toc
        .iter()
        .map(|entry| (entry.level, entry.id.as_str()))
        .collect();
    assert_eq!(ids, [(2, "配置-serverhttp"), (3, "验证"), (2, "验证-1")]);
    assert!(
        rendered
            .head
            .html
            .contains("<h2 id=\"配置-serverhttp\">配置 <code>server.http</code><a class=\"site-heading-anchor\" href=\"#配置-serverhttp\""),
        "{}",
        rendered.head.html
    );
    assert!(rendered.parts.is_empty());
}

#[test]
fn code_blocks_keep_the_first_info_word_and_stay_out_of_the_text() {
    let rendered = page("正文。\n\n```bash run\necho \"<a>\"\n```\n");
    let html = &rendered.head.html;
    assert!(html.contains("data-language=\"bash\""), "{html}");
    assert!(
        html.contains("<code class=\"language-bash\"><span class=\"tok-f\">echo</span> <span class=\"tok-s\">&quot;&lt;a&gt;&quot;</span></code>"),
        "the block is coloured and escaped: {html}"
    );
    assert!(
        html.contains("<span class=\"site-code-lang\">Shell</span>"),
        "{html}"
    );
    assert!(rendered.head.text.contains("正文"));
    assert!(!rendered.head.text.contains("echo"));
}

#[test]
fn text_input_blocks_are_labelled_input_and_text_output_blocks_output() {
    let rendered =
        page("正文。\n\n```text input\n{\"type\":\"subscribe\"}\n```\n\n```text output\nok\n```\n");
    let html = &rendered.head.html;
    assert!(
        html.contains("<span class=\"site-code-lang\">输入</span>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"site-code-lang\">输出</span>"),
        "{html}"
    );
}

#[test]
fn mermaid_blocks_become_diagrams_for_the_browser_to_draw() {
    let rendered = page("```mermaid\ngraph LR\n  A --> B\n```\n");
    let html = &rendered.head.html;
    assert!(html.contains("class=\"site-mermaid\""), "{html}");
    assert!(
        html.contains("data-source=\"graph LR\n  A --&gt; B\""),
        "{html}"
    );
    assert!(!html.contains("site-code"), "{html}");
}

#[test]
fn markdown_links_become_site_routes() {
    let rendered = page("见 [HTTP](02-http.md#路由) 与 [源码](../../examples/hello/src/main.rs)。");
    // pulldown-cmark 对 href 做百分号编码，浏览器按解码后的片段找标题 id。
    let html = &rendered.head.html;
    assert!(
        html.contains("href=\"/docs/guide/http#%E8%B7%AF%E7%94%B1\""),
        "{html}"
    );
    assert!(
        html.contains("href=\"https://github.com/o/r/blob/main/examples/hello/src/main.rs\""),
        "{html}"
    );
}

#[test]
fn a_long_document_splits_at_second_level_headings_and_promotes_the_rest() {
    let rendered = page(&long(
        "# 合同\n\n引言。\n\n## 表格\n\n### 列\n\n正文。\n\n## 详情\n\n#### 细节\n",
    ));
    assert_eq!(rendered.title.as_deref(), Some("合同"));
    assert!(rendered.head.html.contains("<h1 id=\"合同\">"));
    assert!(!rendered.head.html.contains("表格"));
    let titles: Vec<_> = rendered
        .parts
        .iter()
        .map(|part| part.title.as_str())
        .collect();
    assert_eq!(titles, ["表格", "详情"]);
    let table = &rendered.parts[0].chunk;
    assert!(
        table.html.starts_with("<h1 id=\"表格\">表格</h1>"),
        "{}",
        table.html
    );
    assert!(table
        .html
        .contains("<h2 id=\"列\">列<a class=\"site-heading-anchor\""));
    assert_eq!(table.ids, ["表格", "列"]);
    assert_eq!(
        table
            .toc
            .iter()
            .map(|entry| (entry.level, entry.id.as_str()))
            .collect::<Vec<_>>(),
        [(2, "列")]
    );
    assert!(rendered.parts[1].chunk.html.contains("<h3 id=\"细节\">"));
}

#[test]
fn sub_page_addresses_are_readable_short_names_without_the_section_number() {
    let names: PartNames = [("产品定义".to_owned(), "product".to_owned())].into();
    let rendered = named(
        &long("# 合同\n\n## 1. 产品定义\n\n## 2. Wire protocol\n\n## 3. Panel\n\n## 4. panel\n\n## 5. 没登记\n"),
        &names,
    );
    let parts: Vec<_> = rendered
        .parts
        .iter()
        .map(|part| (part.slug.as_str(), part.id.as_str()))
        .collect();
    assert_eq!(
        parts,
        [
            ("product", "1-产品定义"),
            ("wire-protocol", "2-wire-protocol"),
            ("panel", "3-panel"),
            ("panel-2", "4-panel"),
            ("5-没登记", "5-没登记"),
        ],
        "a registered name wins, an ASCII heading names itself, the rest keep the heading id"
    );
    assert!(rendered.parts[0]
        .chunk
        .ids
        .contains(&"1-产品定义".to_owned()));
}

#[test]
fn a_heading_inside_a_container_never_splits_the_page() {
    let rendered = page(&long("# 合同\n\n## 一\n\n> ## 引用里的标题\n\n## 二\n"));
    let titles: Vec<_> = rendered
        .parts
        .iter()
        .map(|part| part.title.as_str())
        .collect();
    assert_eq!(titles, ["一", "二"]);
    assert!(rendered.parts[0].chunk.html.contains("引用里的标题"));
}

#[test]
fn a_long_document_with_a_single_section_stays_whole() {
    let rendered = page(&long("# 合同\n\n## 唯一\n"));
    assert!(rendered.parts.is_empty());
    assert!(rendered.head.html.contains("<h2 id=\"唯一\">"));
}

#[test]
fn hand_written_html_anchors_count_as_ids_of_their_page() {
    let rendered = page(&long(
        "# 合同\n\n## 一\n\n| 词 | 义 |\n| --- | --- |\n| <a id=\"手写锚点\"></a>库身份 | 说明 |\n\n## 二\n",
    ));
    assert!(rendered.parts[0].chunk.ids.contains(&"手写锚点".to_owned()));
    assert!(!rendered.head.ids.contains(&"手写锚点".to_owned()));
}

#[test]
fn gfm_alerts_render_as_semantic_callouts() {
    let rendered = page("> [!TIP]\n> 用 `#[query]` 同时暴露 REST 与 RPC。\n");
    let html = &rendered.head.html;
    assert!(html.contains("data-callout=\"tip\""), "{html}");
    assert!(html.contains("提示"), "{html}");
    assert!(html.contains("同时暴露 REST 与 RPC"), "{html}");
}
