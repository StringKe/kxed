# 路由进阶

本篇给路由起名，在 handler 里按名字生成链接。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-routing"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/posts.rs`：

```rust
use kxed::prelude::*;

pub(crate) async fn index(ctx: AppCtx) -> Result<String, AppErr> {
    let first = ctx.route_url("posts.show", &[("id", "first post")])?;
    Ok(format!("posts, first at {first}\n"))
}

pub(crate) async fn show(Path(id): Path<String>) -> String {
    format!("post {id}\n")
}
```

`src/main.rs`：

```rust
mod posts;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/posts", get(posts::index).name("posts.index"))
                .route("/posts/{id}", get(posts::show).name("posts.show"));
        })
        .run()
        .await
}
```

`.name(..)` 写在 `MethodRoute` 上，handler 里 `ctx.route_url(name, &[(参数名, 值)])?` 按名字生成路径；路径改了，生成链接的代码不用跟着改。

## 验证

```bash exec
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
```

预期输出：

```text output
posts, first at /posts/first%20post
post first post
```

## 命名路由

`ctx.route_url` 返回相对路径，每个参数值按一个路径段 percent-encode：空格写成 `%20`，`/` 写成 `%2F`；`{*rest}` 通配段保留值里的 `/`。要绝对地址时在前面拼 `app.url`，要签名的链接把路径交给 `ctx.signer()?.sign_url(..)`，见 [签名 URL](18-signing-webhooks.md)。

名字在整张应用路由表里唯一，组的前缀不进名字。两条路由同名是启动错误，`config check` 同样列出。名字不存在、缺参数、参数为空或给了路径里没有的参数时返回 500 `http_route_not_found`，这些都是接线错误。`./app routes` 的 name 列显示路由名。

Task、Cron 与 Resident 的上下文没有 `route_url` 方法，先用 `ctx.app()` 取到 `AppCtx` 再调用，例如在通知邮件里拼链接。

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：命名路由的合同
- [HTTP 路由](02-http.md)：`Router`、`MethodRoute` 与路由分组
