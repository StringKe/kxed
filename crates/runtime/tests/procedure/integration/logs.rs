//! 启动日志：每个对外 procedure 一条授权摘要，只要求登录的名字被点名，input 与 output 里的宽 int64 字段各写一条 warn。

use crate::log_capture::{Fields, Logs};
use kxed_core::testing::PluginHarness;
use kxed_runtime::procedure::ProcedurePlugin;
use tracing::Level;

const ACCESS: &str = "rpc procedure access";
const OPEN: &str = "these procedures need a login but no role, permission or can";

fn field<'a>(fields: &'a Fields, name: &str) -> &'a str {
    fields.get(name).map(String::as_str).unwrap_or_default()
}

async fn boot_logged() -> Vec<Fields> {
    let logs = Logs::at(Level::INFO);
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let mut running = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    logs.entries()
}

#[tokio::test]
async fn the_startup_summary_lists_every_public_procedure_and_names_the_ones_open_to_any_login() {
    let logged = boot_logged().await;
    let summary = |name: &str| -> Fields {
        let rows: Vec<&Fields> = logged
            .iter()
            .filter(|fields| {
                field(fields, "message") == ACCESS && field(fields, "procedure") == name
            })
            .collect();
        assert_eq!(rows.len(), 1, "{name}: {rows:?}");
        rows[0].clone()
    };
    assert_eq!(field(&summary("test.ping"), "exposure"), "public");
    assert_eq!(field(&summary("test.echo"), "exposure"), "signed in");
    let guarded = summary("test.audit");
    assert_eq!(field(&guarded, "permission"), "audit.read");
    assert!(
        !logged
            .iter()
            .any(|fields| field(fields, "procedure") == "test.internal"
                && field(fields, "message") == ACCESS),
        "internal procedures never leave the process, so they carry no summary"
    );

    let open: Vec<&Fields> = logged
        .iter()
        .filter(|fields| field(fields, "message").starts_with(OPEN))
        .collect();
    assert_eq!(open.len(), 1, "{open:?}");
    let named: Vec<&str> = field(open[0], "procedures").split(", ").collect();
    for name in ["test.echo", "test.whoami", "test.fetch", "test.receipt"] {
        assert!(
            named.contains(&name),
            "{name} is open to any login: {named:?}"
        );
    }
    for name in ["test.ping", "test.audit", "upload.begin", "session.current"] {
        assert!(
            !named.contains(&name),
            "{name} is public, guarded or built in: {named:?}"
        );
    }
}

#[tokio::test]
async fn a_wide_int64_in_the_input_or_the_output_each_gets_a_warn() {
    let logged = boot_logged().await;
    let warned = |name: &str| -> Vec<String> {
        logged
            .iter()
            .filter(|fields| {
                field(fields, "procedure") == name && field(fields, "message").contains("int64")
            })
            .map(|fields| field(fields, "field").to_owned())
            .collect()
    };
    assert_eq!(warned("test.receipt"), ["output.id"]);
    assert_eq!(warned("test.fetch"), ["input.id", "output"]);
    assert!(warned("test.echo").is_empty());
}
