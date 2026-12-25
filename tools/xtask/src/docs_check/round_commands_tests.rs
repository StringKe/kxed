use super::round_commands::check;

fn pairs() -> Vec<(&'static str, String)> {
    crate::services::documented_commands().into_iter().collect()
}

fn canonical(marker: &str) -> String {
    pairs()
        .into_iter()
        .find(|(name, _)| *name == marker)
        .unwrap()
        .1
}

#[test]
fn copies_in_inline_code_table_cells_and_fences_must_match_commands_rs() {
    let filter = canonical("!test(/^paused::/)");
    let kv = canonical("--test task_storage_redis");
    let table_cell = filter.replace('|', "\\|");
    let document = format!(
        "| 轮次 | 命令 |\n|---|---|\n| `task-sql` | 基础筛选是 `{table_cell}` |\n\n```bash\n{kv}\n```\n\n正文 `{filter}`。\n"
    );
    assert_eq!(
        check("CONTRIBUTING.md", &document, &pairs()),
        Vec::<String>::new()
    );
}

#[test]
fn a_stale_copy_fails_with_the_command_it_must_contain() {
    let kv = canonical("--test task_storage_redis");
    let stale = kv.replace(" --skip process::worker_entry", "");
    let document = format!(
        "说明\n\n```bash\n{stale}\n```\n\n筛选 `binary(storage_sql) & !test(/^paused::/)`。\n"
    );
    let found = check("crates/runtime/docs/REDIS.md", &document, &pairs());
    assert_eq!(found.len(), 2, "{found:#?}");
    assert_eq!(
        found[0],
        format!(
            "crates/runtime/docs/REDIS.md:7: a copy of a services round command differs from tools/xtask/src/services/commands.rs; it must contain `{}`",
            canonical("!test(/^paused::/)")
        )
    );
    assert_eq!(
        found[1],
        format!(
            "crates/runtime/docs/REDIS.md:4: a copy of a services round command differs from tools/xtask/src/services/commands.rs; it must contain `{kv}`"
        )
    );
}
