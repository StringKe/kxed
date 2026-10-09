# Hello

最小 kxed HTTP backend，零环境变量监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-hello
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

这个普通示例选择只依赖便利 facade crate `kxed`。这不限制其他应用直接组合 capability 或 plugin crates。增加进程时不改代码，只改配置；绑定非回环地址时还要在代码里注册 `SecurityPlugin`，hello 没有注册它，直接改 bind 时[预检](../../docs/CONFIGURATION.md#配置预检)同样拒绝。Fabric 地址与 seed、`fabric.psk`、`fabric.placement.expected_nodes`、共享 Task 存储、`server.management.bind` 与 `security.trusted_proxy.policy` 等每一项的单进程与多进程取值，见 [扩容指南的扩容前后对照](../../docs/SCALING.md#扩容前后对照)；缺任一必填项时进程在启动期拒绝，预检用 `KXED_CONFIG_CHECK=1` 运行同一 binary。公网暴露的边界见 [`SECURITY.md`](../../SECURITY.md)，部署清单见 [`deploy/ec2`](../../deploy/ec2/README.md)。
