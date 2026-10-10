# Hello

最小 kxed HTTP backend，零环境变量监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-hello
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

这个普通示例选择只依赖便利 facade crate `kxed`。这不限制其他应用直接组合 capability 或 plugin crates。增加进程时不改代码，只改配置。绑定非回环地址时要设 `server.management.bind`，并且二选一：打开 `security` feature 注册 `SecurityPlugin` 并声明 `security.trusted_proxy.policy`；或在不带 cookie 会话、已有其他 CSRF 措施时显式设 `server.http.allow_without_security = true`。hello 没有 cookie 会话，部署模板按后一种运行它，见 [打包自有应用](../../deploy/README.md#打包自有应用)；两项都没设时直接改 bind，[预检](../../docs/CONFIGURATION.md#配置预检)与启动都拒绝。Fabric 地址与 seed、`fabric.psk`、`fabric.placement.expected_nodes`、共享 Task 存储、`server.management.bind` 与 `security.trusted_proxy.policy` 等每一项的单进程与多进程取值，见 [扩容指南的扩容前后对照](../../docs/SCALING.md#扩容前后对照)；缺任一必填项时进程在启动期拒绝，预检用 `KXED_CONFIG_CHECK=1` 运行同一 binary。公网暴露的边界见 [`SECURITY.md`](../../SECURITY.md)，部署清单见 [`deploy/ec2`](../../deploy/ec2/README.md)。
