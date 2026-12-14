# 快照测试

用 `insta` 比对完整订单回执。屏蔽动态 ID 和时间戳，让测试只在业务字段变化时失败。

## 定义回执与快照

新建 `Cargo.toml`。

```toml
[package]
name = "guide-snapshots"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"

[dev-dependencies]
insta = { version = "1.49", features = ["json"] }
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/receipts.rs`，返回一个包含动态请求 `id`、当前毫秒时间戳 `received_at` 和订单内容的 JSON。

```rust
use kxed::prelude::*;
use std::time::UNIX_EPOCH;

#[derive(Deserialize, Serialize)]
pub(crate) struct Order {
    item: String,
    quantity: u32,
}

#[derive(Serialize)]
pub(crate) struct Receipt {
    id: String,
    received_at: u64,
    order: Order,
}

pub(crate) async fn create(ctx: AppCtx, Json(order): Json<Order>) -> Result<Json<Receipt>, AppErr> {
    let id = ctx.request_context().map(|request| request.request_id().to_owned()).unwrap_or_default();
    let received_at = ctx.now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64);
    Ok(Json(Receipt { id, received_at, order }))
}
```

新建 `src/tests.rs`，用 `response.json_redacted` 把两个动态字段替换成 `"[redacted]"` 后做内联快照断言。

```rust
use crate::receipts;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test]
async fn receipt_matches_the_snapshot() {
    let app = App::new().routes(|router| {
        router.post("/receipts", receipts::create);
    });
    let running = TestApp::start(app).await.unwrap();
    let response = running
        .post_json("/receipts", &kxed::serde_json::json!({ "item": "tea", "quantity": 2 }))
        .await;
    insta::assert_json_snapshot!(response.json_redacted(&["/id", "/received_at"]), @r#"
    {
      "id": "[redacted]",
      "order": {
        "item": "tea",
        "quantity": 2
      },
      "received_at": "[redacted]"
    }
    "#);
    running.shutdown().await.unwrap();
}
```

写 `src/main.rs`：

```rust
mod receipts;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.post("/receipts", receipts::create);
        })
        .run()
        .await
}
```

## 验证

运行 `cargo run`，另开终端查看回执。

```bash exec
curl --fail --silent --header 'Content-Type: application/json' --data '{"item":"tea","quantity":2}' http://127.0.0.1:8080/receipts | grep --only-matching '"order":{[^}]*}'
```

预期输出如下。

```text output
"order":{"item":"tea","quantity":2}
```

执行 `cargo test`。修改回执的固定字段再运行，快照测试应失败。复原字段后重跑应通过。

## 内联快照与文件快照怎么选

- 短响应可以放进测试函数，直接审阅内联快照。
- 长响应省略内联参数，使用 `.snap` 文件。确认差异后再接受新快照。
- `json_redacted` 指向的字段必须存在。字段改名后，同步更新 JSON Pointer。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `json_redacted` 运行时直接 panic | 指针漏写了前导 `/`（如写成 `"id"`），或接口重构后该字段已改名/移除 | JSON Pointer 一律以 `/` 开头（如 `"/id"`、嵌套字段 `"/meta/cursor"`），同步更新改名字段 |
| 第二次跑 `cargo test` 快照对比失败 | 响应里含有未脱敏的请求 ID、UUID 或当前时间戳 | 将所有随运行变化的字段路径加入 `json_redacted(&[..])` |
| 修改接口结构后 `.snap` 文件快照报错 | 返回结构有意变更，旧快照尚未更新 | 安装 `cargo-insta` 后运行 `cargo insta review` 逐条审阅确认新快照 |

继续阅读 [HTTP 参考的 TestApp 方法](../reference/HTTP.md#testapp-方法)、[SPEC 第 1.1 节](../reference/SPEC.md#11-能力边界)、[`crates/kxed/src/testing/README.md`](../../crates/kxed/src/testing/README.md)。
