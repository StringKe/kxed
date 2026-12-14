# 验证插件启动、限流与停机顺序

按 `State → Audit → Work` 启动插件。发出 9 个并发请求后停止服务，检查反向关闭顺序。

## 启动

在仓库根目录运行，无需外部服务。

```bash
cargo run --locked -p kxed-example-plugin-lifecycle
```

## 验证

另开终端查看插件状态，再并发发出 9 个请求。

```bash
curl --fail http://127.0.0.1:8080/; echo
curl --fail -X POST http://127.0.0.1:8080/work/500; echo
for _ in 1 2 3 4 5 6 7 8 9; do
  curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/work/3000 &
done
wait
```

同时占用 8 个槽位后，再来的请求应立即返回 429。在服务终端按 Ctrl-C，检查关闭日志顺序。

```console
plugin lifecycle: work:drain
plugin lifecycle: audit:drain
plugin lifecycle: state:drain
plugin lifecycle: work:shutdown
plugin lifecycle: audit:shutdown
plugin lifecycle: state:shutdown
```

运行 `PluginHarness` 生命周期单元测试。

```bash
cargo test --locked -p kxed-example-plugin-lifecycle
```

## 源码

[src/main.rs](src/main.rs) · [src/plugins/mod.rs](src/plugins/mod.rs) · [src/plugins/tests.rs](src/plugins/tests.rs)
