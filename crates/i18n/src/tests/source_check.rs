use super::*;

const BASELINE: &str = "title = Title\ncart = { $count } items for { $name }\n";

#[test]
fn a_translation_may_drop_a_variable_but_not_invent_one_or_an_unknown_key() {
    let hindi = "title = शीर्षक\ncart = { $count } आइटम\n";
    let broken = "cart = { $cuont } items\ntilte = Title\ntitle =\n    .hint = Hint\n";
    let issues = check_message_sources(
        Some(BASELINE),
        &[(locale("hi"), hindi), (Locale::en(), broken)],
    )
    .expect("valid FTL");
    let text: Vec<String> = issues.iter().map(ToString::to_string).collect();
    assert_eq!(
        text,
        [
            "en `cart` uses variables the client does not pass: $cuont",
            "en `tilte` is not in the baseline",
            "en `title` has no value",
        ]
    );
}

#[test]
fn broken_syntax_and_duplicate_keys_are_errors() {
    assert!(matches!(
        check_message_sources(None, &[(Locale::en(), "title = { $n")]),
        Err(I18nError::Syntax { .. })
    ));
    assert!(matches!(
        check_message_sources(None, &[(Locale::en(), "a = A\na = B\n")]),
        Err(I18nError::Duplicate { .. })
    ));
    assert_eq!(
        check_message_sources(None, &[(Locale::en(), "anything = { $any }\n")]),
        Ok(Vec::new())
    );
}
