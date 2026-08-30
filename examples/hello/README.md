# Hello

最小 kxed HTTP backend，零环境变量监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-hello
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

这个普通示例选择只依赖便利 facade crate `kxed`。这不限制其他应用直接组合 capability 或 plugin crates。增加进程时不改代码，只为每个进程配置可用的 bind、advertise 地址和 seed。
