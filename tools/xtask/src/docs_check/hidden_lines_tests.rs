use super::hidden_lines::check;

const DOCUMENT: &str = "plugins/demo/README.md";

#[test]
fn a_hidden_line_in_a_rust_block_fails_at_its_file_line() {
    let source = "# demo\n\n```rust\nuse a::B;\n# fn main() {}\n```\n";
    let failures = check(DOCUMENT, source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("plugins/demo/README.md:5:"),
        "{failures:?}"
    );
}

#[test]
fn a_hidden_closing_brace_fails_too() {
    let source = "```rust\n# fn page() -> Html {\nHtml::text(\"a\")\n# }\n```\n";
    assert_eq!(check(DOCUMENT, source).len(), 2);
}

#[test]
fn other_languages_and_visible_attributes_pass() {
    let shell = "```bash\n# a comment\n```\n";
    assert!(check(DOCUMENT, shell).is_empty());
    let attribute = "```rust\n#[derive(Debug)]\nstruct A;\n```\n";
    assert!(check(DOCUMENT, attribute).is_empty());
    let indented = "```rust\nfn a() {\n    #[cfg(test)]\n    let x = 1;\n}\n```\n";
    assert!(check(DOCUMENT, indented).is_empty());
}
