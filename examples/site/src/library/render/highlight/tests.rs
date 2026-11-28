use super::highlight;

#[test]
fn rust_tokens_get_classes_and_everything_is_escaped() {
    let html = highlight(
        "rust",
        "// 注释\nlet x: Vec<u8> = vec![1, 2]; #[task]\nfn f<'a>(s: &'a str) -> &'static str { \"<hi>\" }",
    );
    for expected in [
        "<span class=\"tok-c\">// 注释</span>",
        "<span class=\"tok-k\">let</span>",
        "<span class=\"tok-t\">Vec</span>&lt;u8&gt;",
        "<span class=\"tok-f\">vec</span>",
        "<span class=\"tok-n\">1</span>",
        "<span class=\"tok-a\">#[task]</span>",
        "<span class=\"tok-k\">fn</span>",
        "<span class=\"tok-s\">&quot;&lt;hi&gt;&quot;</span>",
    ] {
        assert!(html.contains(expected), "{expected} missing in {html}");
    }
    assert!(!html.contains("<hi>"), "{html}");
}

#[test]
fn ranges_and_field_paths_do_not_swallow_the_dots() {
    let html = highlight("rust", "for i in 0..3 { t.0.run(); }");
    assert!(
        html.contains("<span class=\"tok-n\">0</span>..<span class=\"tok-n\">3</span>"),
        "{html}"
    );
    assert!(
        html.contains("t.<span class=\"tok-n\">0</span>.<span class=\"tok-f\">run</span>"),
        "{html}"
    );
}

#[test]
fn multibyte_text_after_a_number_does_not_split_a_character() {
    let html = highlight("rust", "let n = 1; // 同一份代码，3 个进程\n中文 = 2");
    assert!(html.contains("同一份代码，3 个进程"), "{html}");
    assert!(html.contains("<span class=\"tok-n\">2</span>"), "{html}");
}

#[test]
fn toml_sections_keys_and_values() {
    let html = highlight(
        "toml",
        "[server.http]\nbind = \"127.0.0.1:8080\" # 本机\nenabled = true",
    );
    for expected in [
        "<span class=\"tok-t\">[server.http]</span>",
        "<span class=\"tok-a\">bind</span>",
        "<span class=\"tok-s\">&quot;127.0.0.1:8080&quot;</span>",
        "<span class=\"tok-c\"># 本机</span>",
        "<span class=\"tok-k\">true</span>",
    ] {
        assert!(html.contains(expected), "{expected} missing in {html}");
    }
}

#[test]
fn shell_commands_variables_flags_and_continued_assignments() {
    let html = highlight(
        "bash",
        "KXED__A=1 \\\n  KXED__B=\"x\" \\\n  cargo run --locked | tee $LOG\n# 说明",
    );
    for expected in [
        "<span class=\"tok-a\">KXED__A</span>=1",
        "<span class=\"tok-s\">&quot;x&quot;</span>",
        "<span class=\"tok-f\">cargo</span>",
        "<span class=\"tok-n\">--locked</span>",
        "<span class=\"tok-f\">tee</span>",
        "<span class=\"tok-a\">$LOG</span>",
        "<span class=\"tok-c\"># 说明</span>",
    ] {
        assert!(html.contains(expected), "{expected} missing in {html}");
    }
}

#[test]
fn json_keys_differ_from_values_and_unknown_languages_are_only_escaped() {
    let html = highlight("json", "{\"a\": \"b\", \"n\": 3, \"ok\": true}");
    assert!(
        html.contains("<span class=\"tok-a\">&quot;a&quot;</span>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"tok-s\">&quot;b&quot;</span>"),
        "{html}"
    );
    assert_eq!(highlight("mermaidish", "a<b"), "a&lt;b");
}
