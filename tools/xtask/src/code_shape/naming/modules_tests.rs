use super::modules::{concatenated, path_failures, snake_case};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn owned_module_names_and_the_three_test_shapes_pass() {
    let tree = names(&[
        "crates/x/src/error.rs",
        "crates/x/src/config/check.rs",
        "crates/x/src/config/check_tests.rs",
        "crates/x/src/store/mod.rs",
        "crates/x/src/store/tests/mod.rs",
        "crates/x/src/store/tests/errors.rs",
        "crates/x/src/codec/tests.rs",
        "crates/x/tests/integration/support.rs",
        "crates/x/tests/fixtures/data.json",
    ]);
    assert_eq!(path_failures(&tree), Vec::<String>::new());
}

#[test]
fn vague_modules_orphan_mirrors_and_mixed_test_shapes_fail() {
    let tree = names(&[
        "crates/x/src/utils.rs",
        "crates/x/src/common/mod.rs",
        "crates/x/src/config/cache_tests.rs",
        "crates/x/src/codec/tests.rs",
        "crates/x/src/codec/tests/frames.rs",
        "crates/x/src/store/tests/mod.rs",
        "crates/x/src/store/tests/memory_tests.rs",
        "crates/x/src/backend_tests/mod.rs",
        "crates/x/tests/integration/helpers.rs",
    ]);
    assert_eq!(
        path_failures(&tree),
        [
            "crates/x/src/utils.rs:1: module `utils` does not say what it owns; name it after its main type or concern",
            "crates/x/src/common/mod.rs:1: module `common` does not say what it owns; name it after its main type or concern",
            "crates/x/src/config/cache_tests.rs:1: cache_tests.rs mirrors no module cache.rs or cache/mod.rs beside it; move it to tests/<topic>.rs",
            "crates/x/src/codec/tests.rs:1: crates/x/src/codec has both tests.rs and tests/; keep one of them",
            "crates/x/src/store/tests/memory_tests.rs:1: memory_tests.rs mirrors no module memory.rs or memory/mod.rs beside it; move it to tests/<topic>.rs",
            "crates/x/src/store/tests/memory_tests.rs:1: a *_tests.rs file inside a tests/ directory; name the topic file without the _tests suffix",
            "crates/x/src/backend_tests/: test directories are named tests/, not *_tests/",
            "crates/x/tests/integration/helpers.rs:1: shared test code lives in support.rs or <topic>_support.rs; fixtures/ holds data files",
        ]
    );
}

#[test]
fn a_module_spelling_its_type_without_underscores_fails() {
    let source = [
        "/// pub struct FileUpload",
        "pub struct CodeEditor {",
        "pub enum Mode {}",
    ];
    assert_eq!(
        concatenated("plugins/x/src/fields/codeeditor/mod.rs", &source),
        [
            "plugins/x/src/fields/codeeditor/mod.rs:2: module `codeeditor` spells `CodeEditor` without underscores; name the module `code_editor`"
        ]
    );
    assert!(concatenated("plugins/x/src/fields/code_editor/mod.rs", &source).is_empty());
    assert!(concatenated("plugins/x/src/editor.rs", &source).is_empty());
    assert_eq!(snake_case("HTTPClient"), "http_client");
    assert_eq!(snake_case("Utf8Text"), "utf8_text");
}
