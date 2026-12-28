use super::browser::failures;

fn check(name: &str, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    failures(name, &lines)
}

#[test]
fn prefixed_and_component_local_attributes_pass() {
    let css = ".kxed-nav-item[data-kxed-active=\"true\"] {}\n.kxed-badge[data-variant=\"light\"] {}\n.kxed-table[data-density=\"small\"] {}\n.kxed-chip[data-kxed-size=\"sm\"] {}\n";
    assert_eq!(
        check("crates/livecell/web/src/components/menu/x.css", css),
        Vec::<String>::new()
    );
    let rust = "trigger.data(\"kxed-active\", \"true\").data(\"activeness\", \"1\");\n";
    assert_eq!(
        check("crates/livecell/src/sdui/x.rs", rust),
        Vec::<String>::new()
    );
    let elsewhere = ".x[data-active] {}\n";
    assert_eq!(
        check("crates/plugins/assets/openapi/x.css", elsewhere),
        Vec::<String>::new()
    );
    assert_eq!(
        check(
            "crates/livecell/src/sdui/tests/x.rs",
            "assert!(!html.contains(\"data-size=\"));\n"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        check(
            "crates/livecell/web/src/runtime/dom/__tests__/x.test.mjs",
            "root.setAttribute('data-theme', 'dark')\n"
        ),
        Vec::<String>::new()
    );
}

#[test]
fn unprefixed_runtime_words_fail() {
    let css = ".kxed-global-search-result[data-active=\"true\"] {}\n";
    let rust = "trigger.data(\"active\", \"true\");\n.attr(\"x-bind:data-busy\", \"busy\")\n";
    assert_eq!(
        check("crates/livecell/web/src/shell/account/account.css", css),
        [
            "crates/livecell/web/src/shell/account/account.css:1: data attribute `data-active` is written `data-kxed-active`"
        ]
    );
    assert_eq!(
        check("crates/livecell/src/sdui/x.rs", rust),
        [
            "crates/livecell/src/sdui/x.rs:1: data attribute `data-active` is written `data-kxed-active`",
            "crates/livecell/src/sdui/x.rs:2: data attribute `data-busy` is written `data-kxed-busy`",
        ]
    );
}
