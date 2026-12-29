# Procedure

把创建便签和读取数量各写一次，再分别通过 REST 和 RPC 调用。两个入口共用同一套输入校验，可以返回不同的 HTTP 成功状态码。

## 编写第一个读写接口

`#[query]` 声明查询，`#[mutation]` 声明写操作。这两种函数和 `#[subscription]` 声明的订阅统称 Procedure。框架自动注册带路径的接口，`public` 允许匿名访问。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-procedures"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/main.rs`。示例返回固定 ID 和计数，只测试接口，不保存数据。

```rust
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct NewNote {
    #[garde(length(chars, min = 1, max = 80))]
    pub text: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Note {
    pub id: u32,
    pub text: String,
}

/// 同时暴露 `POST /notes`（返回 201）与 `POST /_rpc/notes.create`（返回 200）；`public` 允许未登录访问。
#[mutation(name = "notes.create", public, post = "/notes", status = 201)]
async fn create(_ctx: &AppCtx, input: NewNote) -> Result<Note, AppErr> {
    let _ = input.pinned;
    Ok(Note { id: 1, text: input.text })
}

/// 同时暴露 `GET /notes/count` 与 `POST /_rpc/notes.count`。
#[query(name = "notes.count", public, get = "/notes/count")]
async fn count(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

## 验证

在工程目录运行 `cargo run`，另开终端执行请求。

```bash exec
curl --silent -X POST http://127.0.0.1:8080/_rpc/notes.create -H 'content-type: application/json' -d '{"text":"hello"}'
echo
curl --silent http://127.0.0.1:8080/notes/count
echo
curl --silent -X POST http://127.0.0.1:8080/_rpc/notes.count -H 'content-type: application/json' -d '{}'
echo
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/notes -H 'content-type: application/json' -d '{"text":""}'
```

预期输出如下。

```text output
{"id":1,"text":"hello"}
1
1
422
```

创建接口回显输入。两次读取分别走 REST 和 RPC，查询函数固定返回 `1`。空文本违反 `#[garde]` 长度限制，调用 `create` 前就会收到 `422`。

先向 RPC 提交同一个空文本，再向两个入口提交有效文本。用状态码核对校验规则和 `status = 201` 的作用范围。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"text":""}' http://127.0.0.1:8080/_rpc/notes.create
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"text":"重试"}' http://127.0.0.1:8080/notes
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"text":"重试"}' http://127.0.0.1:8080/_rpc/notes.create
```

```text output
422
201
200
```

`status = 201` 只改变 REST 创建成功时的状态码。RPC 成功仍返回 `200`。重复创建后计数不变，因为这个示例没有保存数据。

## 列表、记录绑定与发货

要存数据，先接入 [SQLite 与分页](05-database.md)。在 [流式订单](17-procedure-streams.md) 中，发货与订阅都要先确认身份，再按订单 ID 处理记录。对象权限的检查见[认证](07-auth.md#对象级授权)。

在服务端调用另一个 Procedure 用 `ctx.call`。`/_rpc` 使用 kxed 的调用格式。需要 `jsonrpc`、`method`、`id` 字段的客户端请看[独立 JSON-RPC](32-jsonrpc-listener.md)。前端可按[订单客户端示例](../../examples/rpc-clients/README.md)生成 TypeScript、Java 或 PHP 客户端。

## 同名的局部变量与参数

宏会生成同名结构体。若在 `async fn total` 里写 `let total = 1u32;`，编译器会把 `total` 当作模式并报 `E0308`。改用 `let sum = 1u32;` 即可。
