use super::naming_exceptions::states;

const WORDS: &[&str] = &["visible", "open"];

#[test]
fn a_state_list_with_the_same_words_passes() {
    let naming = "由闭包算出的状态值（`open`、`visible`）直接收闭包。\n";
    assert_eq!(states(naming, WORDS), Vec::<String>::new());
}

#[test]
fn a_missing_or_extra_state_word_fails() {
    let naming = "由闭包算出的状态值（`visible`、`selected`）直接收闭包。\n";
    assert_eq!(
        states(naming, WORDS),
        [
            "docs/maintainers/NAMING.md: the state word `open` in setters::STATES is missing from the `由闭包算出的状态值（..）` list",
            "docs/maintainers/NAMING.md: `selected` in the `由闭包算出的状态值（..）` list is not in setters::STATES; add it there or drop it from the list",
        ]
    );
}

#[test]
fn a_naming_file_without_the_state_list_fails() {
    assert_eq!(states("# 命名规范\n", WORDS).len(), 1);
}
