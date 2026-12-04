//! 两个 procedure 用同一个名字时进程启动失败，`config check` 预检给出同一个结论。独立的测试 binary：重名登记会让同 binary 里的其他启动全部失败。
#![cfg(feature = "testing")]

use kxed::prelude::*;
use kxed::testing::TestApp;

#[query(name = "dup.same")]
async fn first(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "dup.same")]
async fn second(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(2)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_duplicate_procedure_name_stops_the_start() {
    let key = serde_json::json!(
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
    );
    let loader = kxed::testing::config()
        .with_override("app.key", key)
        .unwrap();
    let error = TestApp::start(App::new().config(loader))
        .await
        .err()
        .expect("the start must fail");
    let message = error.to_string();
    assert!(
        message.contains("procedure name `dup.same` is declared twice"),
        "{message}"
    );
}
