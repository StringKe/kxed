# 快照测试

接口返回的 JSON 字段较多时，逐个写 `assert_eq!` 既繁琐又容易漏测字段，用快照测试可以一次比对整份响应。本篇结合 `insta` 与 `json_redacted`，把每次都在变的请求 ID 和时间戳脱敏后校验完整订单回执。

## 写代码

第 1 步：新建 `Cargo.toml`，在 `[dev-dependencies]` 中引入 `insta` 与 kxed 的 `testing` 特性：

```toml
[package]
name = "guide-snapshots"
version = "0.0.17-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.17-alpha"

[dev-dependencies]
insta = { version = "1.49", features = ["json"] }
kxed = { version = "0.0.17-alpha", features = ["testing"] }
```

第 2 步：新建 `src/receipts.rs`，返回一个包含动态请求 `id`、当前毫秒时间戳 `received_at` 和订单内容的 JSON：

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

第 3 步：新建 `src/tests.rs`，用 `response.json_redacted` 把两个动态字段替换成 `"[redacted]"` 后做内联快照断言：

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

第 4 步：写 `src/main.rs`：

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

运行 `cargo run`，另开终端调用一次接口确认返回结构（约定见 [怎么读](README.md#怎么读)）：

```bash exec
curl --fail --silent --header 'Content-Type: application/json' --data '{"item":"tea","quantity":2}' http://127.0.0.1:8080/receipts | grep --only-matching '"order":{[^}]*}'
```

预期输出：

```text output
"order":{"item":"tea","quantity":2}
```

再运行 `cargo test`：无论何时运行，`id` 和 `received_at` 都会被替换成固定的 `"[redacted]"`，只要字段名、结构或业务值发生意外改动，测试就会立刻失败并打印逐行对比差异。

## 内联快照与文件快照怎么选

- 短响应写内联快照：像本例这样只有几行的 JSON，直接写在测试代码的 `@r#"..."#` 里，看测试源码就能一眼看到预期结构，不生成额外文件。
- 长响应存 `.snap` 文件：去掉宏里的 `@r#"..."#` 参数，`insta` 会把快照存到 `src/snapshots/` 目录下；接口返回格式变更后跑测试会生成 `.snap.new`，装好 `cargo install cargo-insta` 后运行 `cargo insta review` 交互审阅确认，再把 `.snap` 文件一起提交到 Git。
- 改名防漏检保护：`json_redacted` 传入的 JSON Pointer（如 `"/received_at"`）如果拼错或因重构改名找不到对应字段，测试会直接 panic 报错，避免脱敏悄悄失效（且无需额外开启 `insta` 的 `redactions` 特性）。

`TestApp` 与 `TestResponse` 常用集成断言速查如下（完整列表见 [testing 说明](../../crates/kxed/src/testing/README.md)）：

| 测试需求 | 调用写法 | 说明 |
| --- | --- | --- |
| 校验状态码与机器错误码 | `res.assert_status(422).assert_error_code("validation_failed")` | 失败时自动附带 `diagnosis:` 行指出缺认证、CSRF 或违规字段 |
| 校验局部字段或子集结构 | `res.assert_json_path("/order/quantity", 2)`、`res.assert_json(val)` | 只关心个别字段时用 `assert_json_path`，比对整包结构时用快照 |
| 脱敏动态字段做全量快照 | `insta::assert_json_snapshot!(res.json_redacted(&["/id"]))` | 按 RFC 6901 JSON Pointer 将随机 ID、时间戳固定替换为 `"[redacted]"` |
| 模拟已登录身份与虚拟时钟 | `app.acting_as(principal).await`、`app.clock().travel(dur)` | 免走密码登录直接发受保护请求，或快进时间测试令牌过期与延迟任务 |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `json_redacted` 运行时直接 panic | 指针漏写了前导 `/`（如写成 `"id"`），或接口重构后该字段已改名/移除 | JSON Pointer 一律以 `/` 开头（如 `"/id"`、嵌套字段 `"/meta/cursor"`），同步更新改名字段 |
| 第二次跑 `cargo test` 快照对比失败 | 响应里含有未脱敏的请求 ID、UUID 或当前时间戳 | 将所有随运行变化的字段路径加入 `json_redacted(&[..])` |
| 修改接口结构后 `.snap` 文件快照报错 | 返回结构有意变更，旧快照尚未更新 | 安装 `cargo-insta` 后运行 `cargo insta review` 逐条审阅确认新快照 |

## 参考

- [HTTP 参考的 TestApp 方法](../HTTP.md#testapp-方法)：`TestApp` 与 `TestResponse` 断言方法一览
- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：测试断言与外部生态工具分工
- [`crates/kxed/src/testing/README.md`](../../crates/kxed/src/testing/README.md)：`TestResponse` 辅助方法说明
