use super::removed_names::Matcher;
use super::renames::{CURRENT_SECTIONS, REMOVED};
use super::upgrading_links::check;

const SECTIONS: &[(&str, &str)] = &[("emit_durable", "events"), ("TaskOptions", "task-submit")];

fn found(source: &str) -> Vec<String> {
    check(source, &Matcher::new(REMOVED).unwrap(), SECTIONS)
}

#[test]
fn the_migration_column_writes_the_current_form_outside_the_current_section() {
    let source = "## durable-payload\n\n引入提交：Unreleased\n\n见 [events](#events)。\n\n| 改动 | 迁移 |\n|---|---|\n| 上限先判定 | 改写 `ctx.emit_durable(event)` |\n\n## events\n\n引入提交：Unreleased\n\n| 改动 | 迁移 |\n|---|---|\n| 并入 `emit` | `emit_durable` 改为 `emit` |\n";
    let failures = found(source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("docs/UPGRADING.md:9: section `durable-payload` writes the removed API `emit_durable` in its 迁移 column"));
    let other = source.replace(
        "| 改动 | 迁移 |\n|---|---|\n| 上限先判定",
        "| 迁移 | 改动 |\n|---|---|\n| 上限先判定",
    );
    assert_eq!(found(&other), Vec::<String>::new());
}

#[test]
fn an_older_section_that_mentions_a_removed_name_must_link_its_current_section() {
    let source = "## durable-payload\n\n引入提交：Unreleased\n\n`ctx.emit_durable(event)` 先判定上限。\n\n## events\n\n引入提交：Unreleased\n\n`emit_durable` 并入 `emit`。\n";
    let failures = found(source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("docs/UPGRADING.md:5: section `durable-payload`"));
    assert!(failures[0].ends_with("add [events](#events)"));

    let linked = source.replace("先判定上限。", "先判定上限，现行写法见 [events](#events)。");
    assert_eq!(found(&linked), Vec::<String>::new());
}

#[test]
fn tables_count_as_prose_and_code_blocks_do_not() {
    let table = "## facade-paths\n\n| 旧 | 新 |\n|---|---|\n| `kxed::TaskOptions` | 删除 |\n\n## task-submit\n\n删除 `TaskOptions`。\n";
    assert_eq!(found(table).len(), 1);
    let fenced = "## context-calls\n\n改前：\n\n```rust\nlet options = TaskOptions::default();\n```\n\n## task-submit\n\n删除 `TaskOptions`。\n";
    assert_eq!(found(fenced), Vec::<String>::new());
}

#[test]
fn an_unregistered_or_missing_current_section_is_reported() {
    let unregistered = "## renames\n\n`AxumRouter` 改为 `kxed::axum::Router`。\n";
    let failures = found(unregistered);
    assert_eq!(failures.len(), 1);
    assert!(
        failures[0].contains("has no current section"),
        "{failures:?}"
    );

    let missing = "## facade-paths\n\n`kxed::TaskOptions` 删除，见 [task-submit](#task-submit)。\n";
    let failures = found(missing);
    assert_eq!(failures.len(), 1);
    assert!(
        failures[0].contains("`task-submit` does not exist"),
        "{failures:?}"
    );
}

#[test]
fn every_removed_name_has_a_current_section() {
    for (name, _) in REMOVED {
        assert!(
            CURRENT_SECTIONS.iter().any(|(listed, _)| listed == name),
            "register the UPGRADING section that retires `{name}`"
        );
    }
}
