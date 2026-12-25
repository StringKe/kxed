# 快照测试

用 `insta` 比对订单回执，在快照里替换请求 ID 和接收时间。再故意改动订单数量，检查测试能否发现差异。

## 定义回执与快照

新建 `Cargo.toml`。

```toml
[package]
name = "guide-snapshots"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

测试自行启动 `TestApp`，向 `/receipts` 提交两份茶。这里单独注册测试路由，测试可以独立于命令行启动的服务运行。

新建 `src/tests.rs`。`response.json_redacted` 解码响应中的 JSON，将 `/id` 和 `/received_at` 的值换成 `"[redacted]"`。`insta` 再把处理后的完整对象与函数内的快照比较。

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

`#[cfg(test)]` 让测试模块只参与测试构建。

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

先运行 `cargo test`，确认 `tests::receipt_matches_the_snapshot` 通过。再运行 `cargo run`，另开终端调用服务，检查实际入口也注册了相同路由。

```bash exec
curl --fail --silent --header 'Content-Type: application/json' --data '{"item":"tea","quantity":2}' http://127.0.0.1:8080/receipts | grep --only-matching '"order":{[^}]*}'
```

预期输出如下。

```text output
"order":{"item":"tea","quantity":2}
```

这里的 `grep` 只显示 `order`。去掉管道后的筛选命令会看到服务器生成的请求 ID 和时间戳。快照中的替换值只存在于测试，接口仍然返回原始数据。

## 验证快照能发现回归

保留断言中的快照，只把 `src/tests.rs` 里传给 `post_json` 的 `quantity` 从 `2` 改为 `3`。执行 `INSTA_UPDATE=no cargo test`，这次运行禁止更新快照。预期测试失败，差异位于 `order.quantity`，其余字段保持一致。把输入恢复成 `2` 后重跑，测试应重新通过。

如果测试仍然通过，确认运行记录中确实有这个用例，再检查替换范围。把 `/order` 整体替换会掩盖品名和数量的变化。空字符串作为 JSON Pointer 指向整份响应，不能用它表示「不替换」。

## 动态字段也要验证吗

`json_redacted` 会检查字段存在，但原来的值和类型都不会出现在快照里。即使 `id` 变成空字符串、`received_at` 变成零，只要路径还在，当前快照也可能通过。

需要保证接口状态和字段类型时，在替换前用 `response.assert_status(200)`、`response.json_path::<String>("/id")` 和 `response.json_path::<u64>("/received_at")` 分别检查。再按业务约定断言 ID 非空、时间在预期区间。见[响应断言实现](../../crates/kxed/src/testing/response.rs)。

## 内联快照与文件快照怎么选

- 短响应可以放进测试函数，直接审阅内联快照。
- 长响应省略内联参数，使用 `.snap` 文件。确认差异后再接受新快照。
- 业务字段有意变更时，核对新增、改名和被移除的字段，再审阅快照。仅仅为了让测试重新通过而扩大替换范围，会漏掉同类回归。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `json_redacted` 直接报错 | 字段指针格式不对，或响应中找不到该字段 | 先查看原始 JSON，再核对 `/id`、`/meta/cursor` 等指针。若响应是报错对象，先检查状态码 |
| 第二次跑 `cargo test` 快照对比失败 | 新增动态字段，或本应固定的字段发生变化 | 先确认变化是否符合契约。只替换确实需要忽略的字段，并单独检查它的业务约束 |
| 修改接口结构后 `.snap` 文件快照报错 | 返回结构有意变更，旧快照尚未更新 | 安装 `cargo-insta` 后运行 `cargo insta review` 逐条审阅确认新快照 |

继续阅读 [HTTP 参考的 TestApp 方法](../reference/HTTP.md#testapp-方法)、[SPEC 第 1.1 节](../reference/SPEC.md#11-能力边界)、[`crates/kxed/src/testing/README.md`](../../crates/kxed/src/testing/README.md)。
