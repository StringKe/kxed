# kxed-smoke

`kxed-smoke` 是进程级验证 crate，不是发布的 framework package。它提供两个真实 binary：

- `kxed-smoke`：用 `kxed::App` 注册最小 HTTP 路由并启动完整 facade runtime，用于真实进程启动、路由与健康行为的 smoke 验证；
- `kxed-http-cmp`：同一 endpoint 下对拍 `kxed` 与裸 axum 的本机 HTTP 吞吐，用于观察默认 assembly 的相对开销。

两个 binary 只使用 facade 公开 API，直接依赖 `kxed` 与 `axum`。运行方式：

```text
cargo run --locked -p kxed-smoke
cargo run --locked -p kxed-http-cmp
```

`publish = false` 因为它只服务本仓库的进程验证与对照实验，不承载 stable framework 合同；产品 API 与合同由 `kxed-core`、`kxed` 与各 capability crate 定义。
