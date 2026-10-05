# Hello

最小 kxed HTTP backend，零环境变量监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-hello
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

这个普通示例选择只依赖便利 facade crate `kxed`。这不限制其他应用直接组合 capability 或 plugin crates。增加进程时不改代码，只为每个进程配置可用的 bind、advertise 地址和 seed，并用 `fabric.placement.expected_nodes`（`KXED__FABRIC__PLACEMENT__EXPECTED_NODES`）声明集群规模，放置 quorum 由它推出：`fabric.seeds` 非空而没有它时，进程在启动期 fail-closed 拒绝。绑定非回环地址的进程还要注册 SecurityPlugin 并配置 `server.management.bind`，见 [`SECURITY.md`](../../SECURITY.md)。完整的多进程配置见 [`deploy/ec2`](../../deploy/ec2/README.md) 与 [`docs/CONFIGURATION.md`](../../docs/CONFIGURATION.md)。
