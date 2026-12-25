use super::excerpts::{excerpts, mismatches};

const DOCUMENT: &str = "examples/demo/README.md";
const SOURCE: &str = "pub(crate) enum QuoteError {\n    #[call_failure(\n        code = \"unknown_sku\",\n        status = 404\n    )]\n    UnknownSku(String),\n}\n";

fn check(markdown: &str) -> Vec<String> {
    excerpts(markdown)
        .iter()
        .flat_map(|excerpt| mismatches(DOCUMENT, excerpt, "examples/demo/src/error.rs", SOURCE))
        .collect()
}

#[test]
fn an_excerpt_matches_its_file_across_rustfmt_line_breaks_and_skips_comment_lines() {
    let markdown = "text\n\n<!-- 不编译：摘自 src/error.rs，完整代码由 examples 门禁编译 -->\n```rust,ignore\npub(crate) enum QuoteError {\n    #[call_failure(code = \"unknown_sku\", status = 404)]\n    // 其余变体省略\n    UnknownSku(String),\n}\n```\n";
    let found = excerpts(markdown);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].line, found[0].path), (4, "src/error.rs"));
    assert_eq!(check(markdown), Vec::<String>::new());
}

#[test]
fn a_line_missing_from_the_file_fails_at_its_own_line() {
    let markdown = "<!-- 不编译：摘自 src/error.rs -->\n```rust,ignore\npub(crate) enum QuoteError {\n    UnknownSku(u64),\n}\n```\n";
    assert_eq!(
        check(markdown),
        [
            "examples/demo/README.md:4: `UnknownSku(u64),` is not in examples/demo/src/error.rs, which the 不编译 comment says this block is excerpted from; copy the line from the file, or reword the comment if the block only sketches the usage"
        ]
    );
}

#[test]
fn blocks_that_do_not_claim_an_excerpt_are_not_compared() {
    let markdown = "<!-- 不编译：示意写法，完整文件是 src/error.rs -->\n```rust,ignore\nanything()\n```\n\n```rust\nfn main() {}\n```\n";
    assert!(excerpts(markdown).is_empty());
}
