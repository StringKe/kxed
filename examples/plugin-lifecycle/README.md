# 验证插件启动、限流与停机顺序

按 `State -> Audit -> Work` 启动插件。发出 9 个并发请求后停止服务，检查反向关闭顺序。

自己写插件见[插件开发指南](../../crates/core/docs/PLUGIN.md)。

## 启动

在仓库根目录运行，无需外部服务。

```bash
cargo run --locked -p kxed-example-plugin-lifecycle
```

## 验证

另开终端查看 `ready` 和 `lifecycle`。三个插件按依赖顺序完成 `build`、`start`、`ready`。`POST /work/{millis}` 接受 1 到 3000 毫秒的任务，越界返回 400。成功提交返回 202 和任务编号。

```bash
curl --fail http://127.0.0.1:8080/; echo
curl --fail -i -X POST http://127.0.0.1:8080/work/500
curl -i -X POST http://127.0.0.1:8080/work/3001
curl --fail http://127.0.0.1:8080/; echo
```

重复查询状态，等 `active_work` 回到 0、`work_completed` 增加 1。再并发发出 9 个请求，等待提交响应并检查仍在执行的任务数。

```bash
for _ in 1 2 3 4 5 6 7 8 9; do
  curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/work/3000 &
done
wait
curl --fail http://127.0.0.1:8080/; echo
```

8 个槽位被同时占用后，超出的请求立即返回 429。`wait` 只等待 curl 结束，后台任务可能还在运行。约 3 秒后重新查看状态，`active_work` 应回到 0，再提交一次应恢复 202。插件停止接收任务时，提交失败可返回 503。

在服务终端按 Ctrl+C，检查关闭日志顺序。

```console
plugin lifecycle: work:drain
plugin lifecycle: audit:drain
plugin lifecycle: state:drain
plugin lifecycle: work:shutdown
plugin lifecycle: audit:shutdown
plugin lifecycle: state:shutdown
```

`drain` 阶段通过停止令牌通知仍在运行的任务取消。`PluginHarness` 测试会在任务执行期间停机，确认 `work_cancelled` 增加、`active_work` 归零，并核对完整的启动和关闭顺序。

```bash
cargo test --locked -p kxed-example-plugin-lifecycle
```

## 源码

[src/main.rs](src/main.rs) · [src/plugins/mod.rs](src/plugins/mod.rs) · [src/plugins/tests.rs](src/plugins/tests.rs)
