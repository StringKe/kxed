use super::rust_text::{
    all_comments_and_strings, code_only, comments_and_strings, inline_test_comments_and_strings,
};

const SOURCE: &str = "let a = old_name; // old_name\nlet b = \"old_name\"; let c = '\"'; let r = r#\"old_name\"#;\n/* old_name\n   old_name */ let d: &'static str = r#type;\nlet e = \"跨行\n  old_name\";\n";

#[test]
fn code_keeps_identifiers_and_drops_comments_strings_and_char_literals() {
    let code = code_only(SOURCE);
    let lines: Vec<&str> = code.lines().collect();
    assert_eq!(lines.len(), SOURCE.lines().count());
    assert_eq!(code.matches("old_name").count(), 1, "{code}");
    assert!(lines[0].contains("let a = old_name;"), "{}", lines[0]);
    assert!(lines[1].contains("let c ="), "{}", lines[1]);
    assert!(lines[3].contains("static str = r#type;"), "{}", lines[3]);
}

#[test]
fn the_two_halves_split_every_line_between_them() {
    let prose = comments_and_strings(SOURCE);
    assert_eq!(prose.matches("old_name").count(), 6, "{prose}");
    assert!(!prose.contains("let"), "{prose}");
    let inline_tests =
        "fn live() {}\n#[cfg(test)]\nmod tests {\n    fn helper() { old_name() }\n}\n";
    assert!(!comments_and_strings(inline_tests).contains("old_name"));
    assert!(code_only(inline_tests).contains("old_name"));
}

#[test]
fn byte_raw_strings_are_strings() {
    let source = "let a = br#\"{\"kind\":\"old_name\"}\"#; let b = br\"old_name\"; let c = sub_br;\nlet d = keep;\n";
    let prose = comments_and_strings(source);
    let code = code_only(source);
    assert_eq!(prose.matches("old_name").count(), 2, "{prose}");
    assert!(prose.contains("kind"), "{prose}");
    assert!(
        !code.contains("old_name") && !code.contains("kind"),
        "{code}"
    );
    assert!(
        code.contains("sub_br") && code.contains("let d = keep;"),
        "{code}"
    );
}

#[test]
fn inline_test_prose_is_the_other_half() {
    let source = "// live old_name\nfn live() {}\n#[cfg(test)]\nmod tests {\n    // test old_name\n    const S: &str = \"old_name\";\n}\n";
    let production = comments_and_strings(source);
    let tests = inline_test_comments_and_strings(source);
    assert_eq!(production.matches("old_name").count(), 1, "{production}");
    let lines: Vec<&str> = tests.lines().collect();
    assert!(!lines[0].contains("old_name"), "{tests}");
    assert!(
        lines[4].contains("old_name") && lines[5].contains("old_name"),
        "{tests}"
    );
    assert_eq!(
        all_comments_and_strings(source).matches("old_name").count(),
        3
    );
}
