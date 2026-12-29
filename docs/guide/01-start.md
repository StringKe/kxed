# 第一个应用

从空目录启动 HTTP 服务，确认业务路由、存活检查和就绪检查都能响应。

## 创建最小工程

安装 [Rust](https://rustup.rs/) 1.101.0 或更新的稳定版。在仓库外找一个空目录，运行 `mkdir src`。这一章只有两个文件，`Cargo.toml` 放在工程根目录，`main.rs` 放在 `src` 下。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-start"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/main.rs`。`get(index)` 把首页的 GET 请求交给 `index`，`run()` 启动服务。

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

第一行来自 `index`。`/healthz` 检查进程是否存活，`/readyz` 检查能否接收流量。配置独立管理端口后，要向[运维端口](../../deploy/README.md#运维端口)发送后两次请求。

再请求一个没有注册的地址，随后返回首页。第一条命令只输出状态码，第二条确认服务仍能处理请求。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/unknown
curl --fail --silent http://127.0.0.1:8080/
```

```text output
404
chat backend
```

看到上面的输出后按 `Ctrl-C` 停止服务。接着用 [Procedure](02-procedures.md) 声明读写接口，或运行仓库里的 [hello](../../examples/hello/README.md)。

## 依赖怎么写

教程里的 `kxed = "0.0.19-alpha"` 取自 crates.io。主分支沿用同一个版本号，发布之后又加了很多接口，照版本号装到的包里没有它们。参考手册按主分支编写，依赖示例一律写 git 依赖。照手册接入时，用下面的写法替换版本号那一行，`features` 按要用的能力填写。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["auth"] }
```

同时依赖 `kxed-core` 或 `kxed-plugins` 时，它们也写同一个仓库和分支。一处写版本号、一处写 git，Cargo 会编译出两份互不相通的类型。

首次构建时，Cargo 把当时的提交号记进 `Cargo.lock`。把这个文件提交到版本库，团队和 CI 用的就是同一份源码。想在清单里写明提交，把 `branch = "main"` 换成 `rev = "<提交号>"`。

升级前先读[变更记录](../../CHANGELOG.md#unreleased)，再运行下面的命令并检查锁文件差异。写了 `rev` 时改清单里的提交号。

```bash
cargo update -p kxed
cargo check
```

仓库给几个上游依赖打了补丁，git 依赖不会把补丁带进应用。需要和仓库测试一致时，按[升级指南](../how-to/UPGRADING.md#在独立项目试用当前源码)合并补丁表。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 `Address already in use` | 本机 `8080` 端口已被其他程序占用 | 运行 `KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run`，同步把本章请求端口改成 `9000` |
| 工具链版本过低 | `rustc --version` 低于 1.101.0 | 运行 `rustup update stable` 或安装项目指定版本 |
| 注册路由后启动直接拒绝 | 业务路由占用了 `/healthz`、`/readyz` 或 `/metrics` | 改用其他业务路径，监控探针已由框架自动提供 |
