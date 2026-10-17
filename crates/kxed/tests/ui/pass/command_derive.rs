use kxed::config::{ConfigLoader, ConfigSection, SecretString};
use kxed::prelude::Deserialize;
use kxed::{AppCtx, AppErr};
use kxed_core::command::{
    command_registrations, offline_state, ArgKind, Command, CommandRegistration, CommandTier,
    Output, ParsedArgs,
};
use kxed_core::plugin::PluginId;

struct Billing;

/// 重放一张订单的死信。
///
/// 只处理已经进入死信的订单。
#[derive(Command)]
#[command(name = "ui-orders retry", destructive, plugin = Billing)]
struct ReplayOrder {
    /// 订单号
    order: u64,
    /// 每页条数
    #[arg(long, short, default = 64)]
    limit: usize,
    /// 只打印不重放
    dry_run: bool,
    #[arg(long, value_name = "NAME", conflicts_with = "all")]
    name: Option<String>,
    #[arg(long)]
    all: bool,
    tags: Vec<String>,
}

impl Command for ReplayOrder {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(format!(
            "{} {} {} {:?} {} {:?}",
            self.order, self.limit, self.dry_run, self.name, self.all, self.tags
        )))
    }
}

/// 列出订单。
#[derive(Command)]
#[command(name = "ui-orders list", offline)]
struct ListOrders;

impl Command for ListOrders {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(ctx.environment().map_err(AppErr::internal)?))
    }
}

/// 这段 rustdoc 被 `about` 属性覆盖。
#[derive(Command)]
#[command(
    name = "ui-orders count",
    offline,
    about = "Count orders",
    long_about = "Reads the configuration only."
)]
struct CountOrders {
    /// 这段 rustdoc 被 `help` 属性覆盖。
    #[arg(long, default = 20, range = 1..=100, help = "Rows per page")]
    limit: u32,
    #[arg(long, range = 0..)]
    offset: Option<i64>,
}

impl Command for CountOrders {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(format!("{} {:?}", self.limit, self.offset)).failed())
    }
}

#[derive(Deserialize)]
struct UiProvider {
    #[allow(dead_code)]
    api_key: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(secret_keys = ["provider.api_key"])]
struct UiVaultConfig {
    token: SecretString,
    #[serde(
        rename = "backup-token",
        alias = "backup_token",
        alias = "legacy-backup"
    )]
    backup: Option<SecretString>,
    #[config(secret)]
    dsn: String,
    #[config(default = "eu")]
    region: String,
    #[allow(dead_code)]
    provider: Option<UiProvider>,
}

fn decl(path: &[&str]) -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|decl| decl.path == path)
        .expect("the derive registers the command")
}

/// derive 登记路径、rustdoc、档位、owner 与参数形态；facade 只按这份声明建 clap 命令树。
#[test]
fn derive_registers_the_declaration() {
    let replay = decl(&["ui-orders", "retry"]);
    assert_eq!(replay.about, "重放一张订单的死信。");
    assert_eq!(replay.long_about, "只处理已经进入死信的订单。");
    assert_eq!(replay.tier, CommandTier::Boot);
    assert!(replay.destructive);
    assert!(
        replay.source.ends_with("::ReplayOrder"),
        "{}",
        replay.source
    );
    assert!(!replay.is_visible_to(&[]));
    assert!(replay.is_visible_to(&[PluginId::of::<Billing>()]));
    let shapes: Vec<_> = replay
        .args
        .iter()
        .map(|arg| {
            (
                arg.name,
                arg.kind,
                arg.long,
                arg.short,
                arg.required,
                arg.multiple,
                arg.default,
            )
        })
        .collect();
    assert_eq!(
        shapes,
        [
            ("order", ArgKind::Positional, None, None, true, false, None),
            (
                "limit",
                ArgKind::Value,
                Some("limit"),
                Some('l'),
                false,
                false,
                Some("64")
            ),
            (
                "dry_run",
                ArgKind::Flag,
                Some("dry-run"),
                None,
                false,
                false,
                None
            ),
            (
                "name",
                ArgKind::Value,
                Some("name"),
                None,
                false,
                false,
                None
            ),
            ("all", ArgKind::Flag, Some("all"), None, false, false, None),
            ("tags", ArgKind::Positional, None, None, false, true, None),
        ]
    );
    assert_eq!(replay.args[0].help, "订单号");
    assert_eq!(replay.args[3].value_name, Some("NAME"));
    assert_eq!(replay.args[3].conflicts_with, ["all"]);
    assert!(replay.args[2].validate.is_none());
    let validate = replay.args[0].validate.expect("u64 is validated");
    assert!(validate("7").is_ok() && validate("x").is_err());

    let list = decl(&["ui-orders", "list"]);
    assert_eq!((list.tier, list.destructive), (CommandTier::Offline, false));
    assert!(list.args.is_empty() && list.is_visible_to(&[]));
}

/// `about`、`long_about` 与 `help` 属性覆盖 rustdoc；`range` 进帮助文本，并在解析期拒绝范围外的值。
#[kxed::tokio::test]
async fn attributes_override_rustdoc_and_ranges_are_validated() {
    let count = decl(&["ui-orders", "count"]);
    assert_eq!(count.about, "Count orders");
    assert_eq!(count.long_about, "Reads the configuration only.");
    assert_eq!(count.args[0].help, "Rows per page [range: 1..=100]");
    assert_eq!(count.args[1].help, "[range: 0..]");
    let limit = count.args[0].validate.expect("limit is validated");
    assert!(limit("1").is_ok() && limit("100").is_ok());
    assert_eq!(limit("0").unwrap_err(), "must be in 1..=100");
    assert_eq!(limit("101").unwrap_err(), "must be in 1..=100");
    assert!(limit("many").is_err());
    let offset = count.args[1].validate.expect("offset is validated");
    assert!(offset("0").is_ok() && offset("-1").is_err());

    let Err(outside) = (count.parse)(ParsedArgs::new().push("limit", "101")) else {
        panic!("101 is outside 1..=100");
    };
    assert_eq!(outside.arg, "limit");
    assert!(outside.message.contains("must be in 1..=100"), "{outside}");

    // `Output::failed` 保留结果本身，只把命令标成以 1 退出。
    let parsed = (count.parse)(ParsedArgs::new().push("limit", "20")).expect("valid arguments");
    let ctx = AppCtx::new(offline_state(ConfigLoader::testing().load().unwrap()).unwrap());
    let output = (count.run)(parsed, ctx).await.expect("the command runs");
    assert!(output.is_failed());
    assert_eq!(output.body(), &Output::text("20 None"));
}

/// `parse` 按字段类型取回命令值，`run` 执行 `impl Command`；取值不合法时报出字段名。
#[kxed::tokio::test]
async fn parsed_arguments_build_and_run_the_command() {
    let replay = decl(&["ui-orders", "retry"]);
    let mut args = ParsedArgs::new();
    args.push("order", "7")
        .push("limit", "64")
        .push("tags", "a")
        .push("tags", "b");
    args.set_flag("dry_run");
    let parsed = (replay.parse)(&args).expect("valid arguments");
    let ctx = || AppCtx::new(offline_state(ConfigLoader::testing().load().unwrap()).unwrap());
    let output = (replay.run)(parsed, ctx()).await.expect("the command runs");
    assert_eq!(output, Output::text("7 64 true None false [\"a\", \"b\"]"));

    let Err(invalid) = (replay.parse)(ParsedArgs::new().push("order", "x")) else {
        panic!("x is not a u64");
    };
    assert_eq!(invalid.arg, "order");

    let list = decl(&["ui-orders", "list"]);
    let parsed = (list.parse)(&ParsedArgs::new()).expect("no arguments");
    let output = (list.run)(parsed, ctx()).await.expect("the command runs");
    assert_eq!(output, Output::text("test"));
}

/// 清理订单：给订单号，或 `--all`。位置参数没有长名，字段可以叫 `json`。
#[derive(Command)]
#[command(name = "ui-orders wipe")]
struct WipeOrders {
    #[arg(required_unless = "all")]
    json: Vec<u64>,
    #[arg(conflicts_with = "json")]
    all: bool,
}

impl Command for WipeOrders {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(format!("{:?} {}", self.json, self.all)))
    }
}

/// 「二选一必填」写在声明里：facade 交给 clap 判定，不经 clap 直接调用 `parse` 时同样拒绝两者都缺。
#[test]
fn either_or_arguments_are_declared_and_enforced() {
    let wipe = decl(&["ui-orders", "wipe"]);
    assert_eq!(wipe.args[0].required_unless, ["all"]);
    assert!(!wipe.args[0].required && wipe.args[1].required_unless.is_empty());
    let Err(neither) = (wipe.parse)(&ParsedArgs::new()) else {
        panic!("neither the ids nor --all were given");
    };
    assert_eq!(neither.arg, "json");
    assert!((wipe.parse)(ParsedArgs::new().set_flag("all")).is_ok());
    assert!((wipe.parse)(ParsedArgs::new().push("json", "7")).is_ok());
}

kxed::username_or_id_command! {
    "Customer id from ui-customers list",
    "Customer login name",
    #[command(name = "ui-customers assign", destructive)]
    struct AssignCustomer {
        #[arg(help = "Queue name")]
        queue: String,
    }
}

impl Command for AssignCustomer {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let shown = format!("{} {:?} {:?}", self.queue, self.username, self.id);
        Ok(Output::text(shown))
    }
}

kxed::username_or_id_command! {
    id: String,
    "Customer code from ui-customers list",
    #[command(name = "ui-customers show", offline)]
    struct ShowCustomer;
}

impl Command for ShowCustomer {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(format!("{:?} {:?}", self.username, self.id)))
    }
}

/// facade 路径的 `username_or_id_command!`：前置位置参数排在用户名之前，用户名与 `--id` 二选一，位置参数的说明可以替换。
#[kxed::tokio::test]
async fn username_or_id_commands_take_leading_fields_and_help() {
    let assign = decl(&["ui-customers", "assign"]);
    let shapes: Vec<_> = assign.args.iter().map(|arg| (arg.name, arg.kind)).collect();
    assert_eq!(
        shapes,
        [
            ("queue", ArgKind::Positional),
            ("username", ArgKind::Positional),
            ("id", ArgKind::Value)
        ]
    );
    assert_eq!(assign.args[1].help, "Customer login name");
    assert_eq!(assign.args[1].required_unless, ["id"]);
    assert_eq!(assign.args[2].conflicts_with, ["username"]);
    assert_eq!(assign.args[2].help, "Customer id from ui-customers list");
    let show = decl(&["ui-customers", "show"]);
    assert_eq!(show.args[0].help, "Login username");
    let parsed = (assign.parse)(ParsedArgs::new().push("queue", "vip").push("id", "7"))
        .expect("--id stands in for the username");
    let ctx = AppCtx::new(offline_state(ConfigLoader::testing().load().unwrap()).unwrap());
    let code = (show.parse)(ParsedArgs::new().push("id", "c-7")).expect("the id type is String");
    let shown = (show.run)(code, ctx.clone()).await.unwrap();
    assert_eq!(shown, Output::text("None Some(\"c-7\")"));
    let output = (assign.run)(parsed, ctx).await.expect("the command runs");
    assert_eq!(output, Output::text("vip None Some(7)"));
    let Err(neither) = (assign.parse)(ParsedArgs::new().push("queue", "vip")) else {
        panic!("neither the username nor --id was given");
    };
    assert_eq!(neither.arg, "username");
}

/// `Secret`/`SecretString` 字段（含 `Option`）与 `#[config(secret)]` 字段按配置里的键名登记，`#[serde(alias)]` 的每个别名一并登记，
/// 嵌套结构体里的键由 `secret_keys` 写出路径。
#[test]
fn config_section_registers_secret_keys() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == <UiVaultConfig as ConfigSection>::NAMESPACE)
        .expect("the derive registers the section");
    assert_eq!(
        check.secret_keys,
        [
            "token",
            "backup-token",
            "backup_token",
            "legacy-backup",
            "dsn",
            "provider.api_key"
        ]
    );
}
