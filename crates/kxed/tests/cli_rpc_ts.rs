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
