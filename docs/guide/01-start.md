# 第一个应用

从空目录启动 HTTP 服务，确认业务路由、存活检查和就绪检查都能响应。

## 创建最小工程

安装 [Rust](https://rustup.rs/) 1.98.1 或更新的稳定版。在空目录里创建 `src` 子目录。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-start"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

接着新建 `src/main.rs`：

```rust
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

## 验证

在工程根目录启动服务。

```bash run
cargo run
```

另开终端，请求首页、存活探针和就绪探针。

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期输出如下。

```text output
chat backend
ok
ready
```

看到三行结果后按 `Ctrl-C` 停止服务。接着用 [Procedure](02-procedures.md) 声明读写接口，或运行仓库里的 [hello](../../examples/hello/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 `Address already in use` | 本机 `8080` 端口已被其他程序占用 | 关闭占用进程，或运行 `KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run` 换端口 |
| 工具链版本过低 | `rustc --version` 低于 1.98.1 | 运行 `rustup update stable` 或安装项目指定版本 |
| 注册路由后启动直接拒绝 | 业务路由占用了 `/healthz`、`/readyz` 或 `/metrics` | 改用其他业务路径，监控探针已由框架自动提供 |
