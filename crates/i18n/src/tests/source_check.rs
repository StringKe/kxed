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

#[test]
fn messages_read_from_ftl_write_back_to_the_same_messages() {
    let ftl = "# note\n-brand = Kxed\ntitle = Title\nitems = { $count ->\n    [one] One item for { $name }\n   *[other] { $count } items\n} left of { $total }\nlines =\n    first { \"{\" }\n    second\n";
    let read = read_messages(&Locale::en(), ftl).expect("read");
    let summary: Vec<_> = read
        .iter()
        .map(|m| {
            let names: Vec<_> = m.variables.iter().map(String::as_str).collect();
            (m.key.as_str(), names.join(","))
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("title", String::new()),
            ("items", "count,name,total".to_owned()),
            ("lines", String::new()),
        ]
    );
    assert_eq!(read[2].value, "first { \"{\" }\nsecond");

    let entries = read.iter().map(|m| (m.key.as_str(), m.value.as_str()));
    let written = write_messages(&Locale::en(), entries).expect("write");
    assert_eq!(read_messages(&Locale::en(), &written), Ok(read));
}

#[test]
fn messages_that_cannot_be_translated_as_plain_text_are_refused() {
    let en = Locale::en();
    for ftl in [
        "title = { $n",
        "title =\n    .hint = Hint\n",
        "title = T\n    .hint = H\n",
    ] {
        assert!(
            matches!(read_messages(&en, ftl), Err(I18nError::Syntax { .. })),
            "{ftl}"
        );
    }
    assert!(matches!(
        read_messages(&en, "a = A\na = B\n"),
        Err(I18nError::Duplicate { .. })
    ));
    assert!(write_messages(&en, [("a", "A\nb = B")]).is_ok_and(|ftl| !ftl.contains("\nb =")));
    assert!(write_messages(&en, [("game.title", "Title")]).is_err());
}
