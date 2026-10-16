# Plugin lifecycle

给要写自己 Plugin 的开发者：三个自定义 Plugin 组成依赖图，演示 typed state、框架持有的常驻 service、有界的管理工作，以及收到停机信号后的反向 drain 与 shutdown。应用仍是普通 backend binary，不接触 `NodeId`、tell、ask 或选主。

## 演示的能力

- `require::<P>()` 强依赖与 `after::<P>()` 顺序约束，见 [PLUGIN 第 1 节](../../docs/PLUGIN.md)
- build 期发布 per-App typed state，Plugin 与 HTTP handler 读同一个 `Arc`
- 框架持有的常驻 service：全图 ready 之后才运行，经 `PluginStopToken` 退出
- `PluginTasks` scope 登记有界的 managed work，容量满时可见地拒绝
- drain、shutdown 按依赖的反向顺序执行

## 依赖图

```text
StatePlugin -> AuditPlugin
StatePlugin -> WorkPlugin
AuditPlugin -after-> WorkPlugin
```

`AuditPlugin` 用 `require::<StatePlugin>()` 声明缺失就拒绝启动的依赖。`WorkPlugin` 同样 require `StatePlugin`，并用 `after::<AuditPlugin>()` 声明 Audit 存在时排在它后面。build、start、ready 按 `State -> Audit -> Work` 执行，drain 与 shutdown 按 `Work -> Audit -> State` 执行。

## 怎么跑

```bash
cargo run --locked -p kxed-example-plugin-lifecycle
```

进程监听 `127.0.0.1:8080`，不需要外部服务。另开一个终端：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail -X POST http://127.0.0.1:8080/work/500
for _ in 1 2 3 4 5 6 7 8 9; do
  curl --silent --output /dev/null --write-out '%{http_code}\n' \
    -X POST http://127.0.0.1:8080/work/3000 &
done
wait
```

## 预期输出

`GET /` 只读 typed state，不创建 managed task；`lifecycle` 是已经执行过的 hook，`service_ticks` 随运行时长增长：

```text
{"ready":true,"service_ticks":<n>,"work_started":0,"work_completed":0,"work_cancelled":0,"active_work":0,"lifecycle":[...]}
```

`POST /work/500` 接纳一项工作：

```text
accepted work <n>
```

并发的 9 次 `POST /work/3000` 里至多 8 次得到 `202`，其余是 `429`（`work capacity is full`）。millis 不在 1 到 3000 之间时返回 400，生命周期已经关门时返回 503。

在运行 `cargo run` 的终端按 Ctrl-C 或向进程发 SIGTERM，stdout 末尾是：

```text
plugin lifecycle: work:drain
plugin lifecycle: audit:drain
plugin lifecycle: state:drain
plugin lifecycle: work:shutdown
plugin lifecycle: audit:shutdown
plugin lifecycle: state:shutdown
```

## 看什么

- `WorkPlugin` 的 `heartbeat-service` 在 service startup barrier 之后才开始累加 `service_ticks`；ready hook 先确认 work scope 已发布，再把应用 state 标成 ready。
- handler 先取得固定容量的 permit，再经 typed state 里保存的 `PluginTasks` 登记工作，普通 HTTP 请求不会变成 Plugin task。
- 已接纳的工作同时等待 `PluginStopToken`：drain 取消 stop token 后，未完成的工作立即结束并计入 `work_cancelled`，不占用 shutdown 预算，由同一个 Plugin task registry 等它退出。

## 关键代码

- [src/main.rs](src/main.rs)：`GET /`、`POST /work/{millis}` 与 App 组装。
- [src/plugins/mod.rs](src/plugins/mod.rs)：三个 Plugin 的 hook、typed state、常驻 service 与工作容量。

## 测试

```bash
cargo test --locked -p kxed-example-plugin-lifecycle
```

用例经 `kxed::testing::PluginHarness` 启动同一组三个 Plugin，断言 ready 状态、managed work 完成、在途 work 响应 stop token 后在 shutdown 预算内结束、反向 drain 与 shutdown 顺序，以及最终的 `Stopped` 状态。

## 相关教程

- [Plugin 开发指南](../../docs/PLUGIN.md)
