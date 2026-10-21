use super::rust_text::{code_only, comments_and_strings};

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
