# Plugin lifecycle

这个应用展示 kxed custom Plugin 的完整产品路径。它选择只依赖便利 facade crate `kxed`，仍然是一个普通 backend binary，不接触 `NodeId`、tell、ask、steal 或选主；其他应用也可以直接依赖 `kxed-core` 实现同一个 Plugin contract。

## 组合关系

应用注册三个 custom Plugin：

```text
StatePlugin -> AuditPlugin
StatePlugin -> WorkPlugin
AuditPlugin -after-> WorkPlugin
```

`AuditPlugin` 用 `require::<StatePlugin>()` 声明缺失就拒绝启动的强依赖。`WorkPlugin` 同时 require `StatePlugin`，并用 `after::<AuditPlugin>()` 声明 Audit 存在时的顺序约束。

`StatePlugin` 在 build 发布 per-App `LifecycleState`。后续 Plugin 和普通 HTTP handler 都通过 typed state 读取同一个 `Arc`。build、start、ready 按 `State -> Audit -> Work` 执行；收到 SIGINT 或 SIGTERM 后，drain 和 shutdown 都按 `Work -> Audit -> State` 执行。

`WorkPlugin` 注册一个常驻 `heartbeat-service`。它由框架持有，在全图 ready 后经过 service startup barrier 才运行，并通过 `PluginStopToken` 响应退出。Plugin 的 ready hook 校验公开 work scope 已发布，然后才标记应用 state ready。

## HTTP 表面

运行应用：

```bash
cargo run --locked -p kxed-example-plugin-lifecycle
```

普通 `GET /` 只读取 typed state，不创建 managed task：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/readyz
```

`POST /work/{millis}` 是显式、低频、有限的管理工作入口，不是普通请求执行模型。每项工作只允许 1 到 3000 ms，同时最多接纳 8 项。handler 先取得固定容量 permit，再通过保存在 typed state 中的公开 `PluginTasks` scope 登记 work task：

```bash
curl --fail -X POST http://127.0.0.1:8080/work/500
for _ in 1 2 3 4 5 6 7 8 9; do
  curl --silent --output /dev/null --write-out '%{http_code}\n' \
    -X POST http://127.0.0.1:8080/work/3000 &
done
wait
```

接纳返回 `202 Accepted`，业务容量已满返回可见的 `429 Too Many Requests`，生命周期已经关门则返回 `503 Service Unavailable`。已接纳 work 是最长 3 秒的有限 future，同时等待 `PluginStopToken`：drain 取消 stop token 后，未完成的 work 立即结束并计入 `/` 返回的 `work_cancelled`，不占用 shutdown deadline；同一个 Plugin task registry 负责等它退出。普通 HTTP 请求不会被转换成 Plugin task。

向进程发送 SIGTERM 后，stdout 的 custom lifecycle 后缀应为：

```text
plugin lifecycle: work:drain
plugin lifecycle: audit:drain
plugin lifecycle: state:drain
plugin lifecycle: work:shutdown
plugin lifecycle: audit:shutdown
plugin lifecycle: state:shutdown
```

编译和静态门禁：

```bash
cargo check --locked -p kxed-example-plugin-lifecycle
cargo test --locked -p kxed-example-plugin-lifecycle
cargo clippy --locked -p kxed-example-plugin-lifecycle --all-targets -- -D warnings
cargo xtask code-shape
```

单元测试通过 facade 的 `kxed::testing::PluginHarness` 启动同一组三个 Plugin，验证 ready 状态、managed work 完成、在途 work 响应 stop token 后在 shutdown 预算内结束、反向 drain/shutdown 顺序和最终 `Stopped` lifecycle。它断言运行行为，不读取或匹配源代码内容。
