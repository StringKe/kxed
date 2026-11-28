use kxed::config::ConfigLoader;
use kxed::{AppCtx, AppErr};
use kxed_core::command::{
    command_registrations, offline_state, ArgKind, Command, CommandRegistration, Output, ParsedArgs,
};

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

fn registration(path: &[&str]) -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .expect("the macro registers the command")
}

/// facade 路径的 `username_or_id_command!`：前置位置参数排在用户名之前，用户名与 `--id` 二选一，位置参数的说明可以替换。
#[kxed::tokio::test]
async fn username_or_id_commands_take_leading_fields_and_help() {
    let assign = registration(&["ui-customers", "assign"]);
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
    let show = registration(&["ui-customers", "show"]);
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
