# plugin-lifecycle

通过三个自定义插件组成的有向依赖图，演示插件拓扑启动顺序、强类型共享状态、受管后台工作池过载保护，以及收到退出信号后的逆序排空与停机。

## 核心看点

- 用 `require::<P>()` 声明缺失即拒绝启动的强依赖，用 `after::<P>()` 声明存在时的先后顺序，契约见 [Plugin 开发指南](../../crates/core/docs/PLUGIN.md)。
- 在 `build` 阶段注册应用级共享状态，让后续插件与 HTTP 路由零锁争用读取同一份 `Arc` 实例。
- 常驻后台心跳协程在全图通过 `ready` 屏障后才启动，并通过 `PluginStopToken` 监听停机信号。
- `PluginTasks` 将并发后台工作固定限制在 8 个以内，超额请求立即返回 `429` 拒绝堆积，进入 `drain` 阶段时主动取消未完任务以守住停机时限。

```mermaid
flowchart LR
    state["StatePlugin"] --> audit["AuditPlugin"]
    state --> work["WorkPlugin"]
    audit -.->|"after"| work
```

正向启动（`build` -> `start` -> `ready`）严格按 `State -> Audit -> Work` 执行；反向停机（`drain` -> `shutdown`）严格按 `Work -> Audit -> State` 执行。

## 本地运行

在仓库根目录启动服务，零外部依赖，默认监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-plugin-lifecycle
```

## 验证请求

另开终端查看插件状态快照、提交单次任务，再并发打入 9 个长耗时请求验证容量上限：

```bash
curl --fail http://127.0.0.1:8080/; echo
curl --fail -X POST http://127.0.0.1:8080/work/500; echo
for _ in 1 2 3 4 5 6 7 8 9; do
  curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/work/3000 &
done
wait
```

预期 9 个并发请求中至多 8 个返回 `202`，超出容量的第 9 个立即返回 `429`。随后在服务终端按 `Ctrl-C` 发送停机信号，标准输出按依赖逆序打印排空与关闭日志：

```console
plugin lifecycle: work:drain
plugin lifecycle: audit:drain
plugin lifecycle: state:drain
plugin lifecycle: work:shutdown
plugin lifecycle: audit:shutdown
plugin lifecycle: state:shutdown
```

运行 `PluginHarness` 生命周期单元测试：

```bash
cargo test --locked -p kxed-example-plugin-lifecycle
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 挂载 `GET /` 与 `POST /work/{millis}` 路由并组装三个自定义 Plugin |
| [src/plugins/mod.rs](src/plugins/mod.rs) | `StatePlugin`、`AuditPlugin`、`WorkPlugin` 的依赖图、生命周期钩子与容量控制 |
| [src/plugins/tests.rs](src/plugins/tests.rs) | 使用 `PluginHarness` 验证就绪屏障、任务取消与反向关停顺序 |
