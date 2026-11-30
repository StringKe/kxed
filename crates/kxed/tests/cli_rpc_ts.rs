#![cfg(all(feature = "testing", feature = "rpc-ts"))]

//! 文档里的两步原样走一遍：`./app rpc describe > server.json`，再 `./app rpc ts server.json out.ts`；`--check` 在文件漂移后以 1 退出。

use kxed::config::ConfigLoader;
use kxed::prelude::*;

#[query(name = "probe.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

fn app() -> App {
    App::new()
        .without_logging()
        .config(ConfigLoader::testing())
        .api_version(2)
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_describe_output_feeds_the_typescript_generator_and_check_catches_drift() {
    let directory = tempfile::tempdir().unwrap();
    let described = app().call(["rpc", "describe"]).await;
    assert_eq!(described.code, 0, "{}", described.stderr);
    let server = directory.path().join("server.json");
    std::fs::write(&server, &described.stdout).unwrap();
    let out = directory.path().join("kxed-rpc.ts");
    let (server, out_arg) = (server.display().to_string(), out.display().to_string());

    let generated = app()
        .call(["rpc", "ts", server.as_str(), out_arg.as_str()])
        .await;
    assert_eq!(
        generated.code, 0,
        "{}\n{}",
        generated.stdout, generated.stderr
    );
    let source = std::fs::read_to_string(&out).unwrap();
    assert!(source.contains("export const API_VERSION = 2"), "{source}");
    assert!(
        source.contains("ping(input?: null, options?: CallOptions): Promise<string>"),
        "{source}"
    );

    let checked = app()
        .call(["rpc", "ts", "--check", server.as_str(), out_arg.as_str()])
        .await;
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    std::fs::write(&out, source.replace("API_VERSION = 2", "API_VERSION = 1")).unwrap();
    let drifted = app()
        .call(["rpc", "ts", "--check", server.as_str(), out_arg.as_str()])
        .await;
    assert_eq!(
        drifted.code, 1,
        "a drifted client fails --check: {}",
        drifted.stdout
    );

    let misused = app()
        .call(["rpc", "ts", "--target", "desktop", server.as_str()])
        .await;
    assert_eq!(misused.code, 64, "{}", misused.stderr);
}

struct MustNotBootPlugin;

impl kxed::plugin::Plugin for MustNotBootPlugin {
    fn build(&mut self, _ctx: &mut kxed::plugin::PluginBuild) -> kxed::plugin::PluginResult {
        panic!("offline rpc describe must not build or start plugins");
    }
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_describe_runs_offline_without_starting_plugins_and_emits_pure_json() {
    let described = app()
        .plugin(MustNotBootPlugin)
        .call(["rpc", "describe"])
        .await;
    assert_eq!(described.code, 0, "{}", described.stderr);
    let doc: serde_json::Value =
        serde_json::from_str(&described.stdout).expect("stdout must be pure JSON");
    assert_eq!(doc["api_version"], 2);
    let names: Vec<&str> = doc["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(names.contains(&"probe.ping"), "{names:?}");
    assert!(
        !names.contains(&"auth.login"),
        "without plugin_builtins, auth.login stays hidden: {names:?}"
    );
    // 离线模式不启动 plugin，运行期 ProcedureLayers 的 limits 字段为空对象。
    for entry in doc["procedures"].as_array().unwrap() {
        assert_eq!(entry["limits"], serde_json::json!({}), "{entry}");
    }
}

#[cfg(all(feature = "auth", feature = "auth-sqlite"))]
#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_describe_offline_includes_plugin_builtins_when_accounts_enabled() {
    let described = app()
        .plugin(MustNotBootPlugin)
        .plugin(kxed::plugins::auth::AuthPlugin::new().with_accounts())
        .call(["rpc", "describe"])
        .await;
    assert_eq!(described.code, 0, "{}", described.stderr);
    let doc: serde_json::Value =
        serde_json::from_str(&described.stdout).expect("stdout must be pure JSON");
    assert_eq!(doc["api_version"], 2);
    let names: Vec<&str> = doc["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(names.contains(&"auth.login"), "{names:?}");
    assert!(names.contains(&"auth.login_two_factor"), "{names:?}");
}

#[cfg(feature = "auth")]
struct AlwaysValidSession;

#[cfg(feature = "auth")]
impl kxed::plugins::auth::AuthSessionValidator for AlwaysValidSession {
    async fn is_valid(
        &self,
        _session: &kxed::plugins::auth::StoredAuthSession,
    ) -> Result<bool, kxed::plugins::auth::AuthError> {
        Ok(true)
    }
}

#[cfg(feature = "auth")]
#[kxed::tokio::test(flavor = "multi_thread")]
async fn offline_describe_and_online_describe_produce_byte_identical_ts_output() {
    use kxed::plugins::auth::{AuthPlugin, AuthPrincipal, MemoryAuthStore};

    let build_app = || {
        App::new()
            .without_logging()
            .config(kxed::testing::config())
            .api_version(2)
            .plugin(
                AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), AlwaysValidSession),
            )
    };
    let offline = build_app().call(["rpc", "describe"]).await;
    assert_eq!(offline.code, 0, "{}", offline.stderr);
    let offline_doc: serde_json::Value = serde_json::from_str(&offline.stdout).unwrap();

    let server = kxed::testing::TestApp::start(build_app()).await.unwrap();
    let online_doc: serde_json::Value = server
        .acting_as(AuthPrincipal::new("7"))
        .await
        .get("/_rpc/_describe")
        .await
        .assert_status(200)
        .json();
    assert_eq!(offline_doc, online_doc);

    let dir = tempfile::tempdir().unwrap();
    let offline_json = dir.path().join("offline.json");
    let online_json = dir.path().join("online.json");
    std::fs::write(&offline_json, &offline.stdout).unwrap();
    std::fs::write(&online_json, serde_json::to_string(&online_doc).unwrap()).unwrap();

    let from_offline = app()
        .call(["rpc", "ts", offline_json.to_str().unwrap(), "-"])
        .await;
    assert_eq!(from_offline.code, 0, "{}", from_offline.stderr);
    let from_online = app()
        .call(["rpc", "ts", online_json.to_str().unwrap(), "-"])
        .await;
    assert_eq!(from_online.code, 0, "{}", from_online.stderr);
    assert_eq!(from_offline.stdout, from_online.stdout);
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_ts_supports_dash_output_stderr_note_and_rejects_check_with_dash() {
    let dir = tempfile::tempdir().unwrap();
    let described = app().call(["rpc", "describe"]).await;
    assert_eq!(described.code, 0, "{}", described.stderr);
    let server = dir.path().join("server.json");
    std::fs::write(&server, &described.stdout).unwrap();
    let file_out = dir.path().join("kxed-rpc.ts");

    let to_file = app()
        .call([
            "rpc",
            "ts",
            server.to_str().unwrap(),
            file_out.to_str().unwrap(),
        ])
        .await;
    assert_eq!(to_file.code, 0, "{}", to_file.stderr);
    let file_source = std::fs::read_to_string(&file_out).unwrap();

    let to_stdout = app()
        .call(["rpc", "ts", server.to_str().unwrap(), "-"])
        .await;
    assert_eq!(to_stdout.code, 0, "{}", to_stdout.stderr);
    assert_eq!(to_stdout.stdout, file_source);
    assert!(
        to_stdout.stderr.contains("wrote -"),
        "expected stderr note, got: {}",
        to_stdout.stderr
    );
    assert!(
        !to_stdout.stdout.contains("wrote "),
        "stdout must contain only TS source"
    );

    let check_dash = app()
        .call(["rpc", "ts", "--check", server.to_str().unwrap(), "-"])
        .await;
    assert_eq!(check_dash.code, 64, "{}", check_dash.stderr);

    let double_stdin = app()
        .call([
            "rpc",
            "ts",
            "--target",
            "desktop",
            "-",
            "-",
            file_out.to_str().unwrap(),
        ])
        .await;
    assert_eq!(double_stdin.code, 64, "{}", double_stdin.stderr);

    let help = app().call(["rpc", "ts", "--help"]).await;
    assert_eq!(help.code, 0, "{}", help.stderr);
    assert!(
        help.stdout.contains("autoTransport(ws, http)"),
        "{}",
        help.stdout
    );
    assert!(
        !help.stdout.contains("autoTransport(baseUrl)"),
        "{}",
        help.stdout
    );
}
