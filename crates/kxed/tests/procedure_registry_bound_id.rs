//! 带 `Found` 的 procedure 的 input 再声明 `id` 字段时进程启动失败。独立的测试 binary：这个登记会让同 binary 里的其他启动全部失败。
#![cfg(feature = "testing")]

use kxed::prelude::*;
use kxed::procedure::ProcedureBind;
use kxed::testing::TestApp;

/// 与 seaorm 的 `Found<E>` 同名同形：宏按类型末段认出它。
struct Found<T>(Row, std::marker::PhantomData<T>);

struct Row;

struct RowTable;

impl ProcedureBind for Found<RowTable> {
    type Key = u64;
    type Resource = Row;

    async fn bind(_ctx: &AppCtx, _key: u64) -> Result<Self, AppErr> {
        Ok(Self(Row, std::marker::PhantomData))
    }

    fn resource(&self) -> &Row {
        &self.0
    }
}

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
struct Rename {
    #[garde(skip)]
    id: u64,
}

#[mutation(name = "bound.rename", can = "update")]
async fn rename(_ctx: &AppCtx, _row: Found<RowTable>, _input: Rename) -> Result<(), AppErr> {
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_input_that_redeclares_id_stops_the_start() {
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
        message.contains("procedure `bound.rename`")
            && message.contains("must not declare an `id` field"),
        "{message}"
    );
}
