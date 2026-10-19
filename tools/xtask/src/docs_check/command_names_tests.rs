use super::command_names::{
    builtin_paths, constant, declared, destructive, invocations, table, Catalog,
};
use super::markdown::outline;
use std::collections::BTreeMap;

const DECLARATIONS: &str = r#"/// 文档注释里的示例不是声明：#[command(name = "orders replay")]
#[derive(Command)]
#[command(
    name = "task dead purge",
    owners = [TaskPlugin],
    destructive,
    about = "Purge dead letters (a destructive step); see \"task dead list\")]",
    long_about = "name = \"not a path\""
)]
pub struct Purge;

#[derive(Command)]
#[command(name = "token", offline)]
struct Token {
    #[arg(long, value_name = "N", default = 1)]
    destructive: u64,
}

const HINT: &str = "write #[command(name = \"orders replay\")]";
"#;

fn shipped(names: &[(&str, bool)]) -> BTreeMap<String, bool> {
    let names = names.iter();
    names
        .map(|(name, destructive)| ((*name).to_owned(), *destructive))
        .collect()
}

fn catalog() -> Catalog {
    Catalog {
        shipped: shipped(&[
            ("about", false),
            ("config check", false),
            ("config show", false),
            ("help", false),
            ("serve", false),
            ("task dead list", false),
            ("task dead purge", true),
            ("task show", false),
        ]),
        samples: ["token".to_owned()].into(),
    }
}

fn invoked(document: &str) -> Vec<String> {
    invocations("docs/X.md", &outline(document), &catalog())
}

#[test]
fn declarations_span_lines_and_ignore_strings_comments_and_arg_attributes() {
    assert_eq!(
        declared(DECLARATIONS),
        [
            ("task dead purge".to_owned(), true),
            ("token".to_owned(), false)
        ]
    );
}

#[test]
fn builtin_paths_come_from_path_lists_and_constants() {
    let source = "pub(crate) const CONFIG_CHECK: [&str; 2] = [\"config\", \"check\"];\nconst SHOW: Builtin = Builtin {\n    path: &[\"config\", \"show\"],\n};\nfn names(&self, path: &[&str]) -> bool { true }\n";
    assert_eq!(builtin_paths(source), ["config show"]);
    assert_eq!(
        constant(source, "CONFIG_CHECK"),
        Some(vec!["config".to_owned(), "check".to_owned()])
    );
    assert_eq!(constant(source, "RESERVED_ROOTS"), None);
}

#[test]
fn invocations_resolve_to_a_command_a_group_or_a_sample_command() {
    let document = "运行 `./app task dead list --name x`、`./app task show 42`、`./app task dead`、`./app config show server`、`./app help task`、`token=\"$(./app token ..)\"`、`./app <command>` 与 `./app --help`，路径 `bin/./app nope` 不是调用。\n\n```bash exec\ncargo run -- task dead list\ncargo run -- orders charge 7\n```\n\n```rust\n#[derive(Command)]\n#[command(name = \"orders charge\")]\nstruct Charge;\n```\n\n```yaml\ncommand: ./app nope\n```\n";
    assert_eq!(invoked(document), Vec::<String>::new());
}

#[test]
fn an_unknown_path_fails_in_inline_code_and_in_shell_blocks() {
    let document = "运行 `./app task deadletter list` 或 `cargo run -- abuot`。\n\n```bash\n./app task lst | jq .\n```\n";
    let found = invoked(document);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(
        found[0].starts_with("docs/X.md:1: `./app task deadletter list` names no command"),
        "{found:#?}"
    );
    assert!(
        found[1].starts_with("docs/X.md:1: `cargo run -- abuot` names no command"),
        "{found:#?}"
    );
    assert!(
        found[2].starts_with("docs/X.md:4: `./app task lst` names no command"),
        "{found:#?}"
    );
}

#[test]
fn the_command_tables_list_exactly_the_shipped_commands() {
    let complete = "## 内建命令\n\n| 命令 | 作用 |\n|---|---|\n| `serve` | 启动 |\n| `about` | 版本 |\n| `config check` | 预检 |\n| `config show [<namespace>] [--all]` | 配置 |\n| `task show <id>` | 查看 |\n| `task dead list [--name <task>]` | 死信 |\n| `help [<command>]` | 帮助 |\n\n| 调用 | 结局 |\n|---|---|\n| `ctx.submit(task)` | 有效 |\n\n## plugin\n\n| 命令 | plugin |\n|---|---|\n| `task dead purge <id>…`、`task dead purge --all` | Task |\n";
    let shipped = catalog().shipped;
    assert_eq!(
        table("docs/guide/09-commands.md", &outline(complete), &shipped),
        Vec::<String>::new()
    );

    let drifted = complete
        .replace("| `about` | 版本 |\n", "")
        .replace("`task show <id>`", "`task inspect <id>`");
    let found = table("docs/guide/09-commands.md", &outline(&drifted), &shipped);
    assert_eq!(found, [
        "docs/guide/09-commands.md:8: `task inspect <id>` in the command table is not a command the binary has",
        "docs/guide/09-commands.md:5: command `about` is compiled into the binary but missing from the command tables; add a row whose first cell starts with it",
        "docs/guide/09-commands.md:5: command `task show` is compiled into the binary but missing from the command tables; add a row whose first cell starts with it",
    ]);
}

#[test]
fn the_destructive_list_matches_the_destructive_markers() {
    let shipped = shipped(&[
        ("auth revoke", true),
        ("task dead purge", true),
        ("task list", false),
    ]);
    let spec = "前言。\n\n破坏性命令（`task dead purge`、`auth revoke`）在终端上确认一次，`task list` 不确认。\n";
    assert_eq!(destructive(spec, &shipped), Vec::<String>::new());

    let drifted = spec.replace("`auth revoke`", "`task list`");
    assert_eq!(destructive(&drifted, &shipped), [
        "docs/SPEC.md:3: `auth revoke` is declared #[command(destructive)] but missing from the destructive command list",
        "docs/SPEC.md:3: `task list` is in the destructive command list but no declaration of that name is #[command(destructive)]",
    ]);
    let missing = destructive("没有清单。\n", &shipped);
    assert_eq!(missing.len(), 1, "{missing:#?}");
}
