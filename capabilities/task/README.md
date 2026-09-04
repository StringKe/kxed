# kxed-task

`kxed-task` 是 kxed 唯一的 Task capability crate。它拥有 declaration registry、四种 trigger、三种 mode、queue、Cron owner、Map coordinator、result ledger 和 drain，并通过唯一的 `TaskPlugin` 接入 Plugin lifecycle。

应用可以直接依赖本 crate 并注册 `TaskPlugin`，也可以使用 `kxed` facade 的默认 assembly；两条路径使用同一个 `TaskPlugin` 合同。Cron、Map 和 MapReduce 都不是独立 Plugin。

```toml
kxed-task = "0.1"
```

N=1 的 `LocalTaskAdapter` 只返回本机 route，跳过 socket 与 Fabric frame。业务 API 不暴露 NodeId、`tell` 或 `ask`。

API 文档：https://docs.rs/kxed-task
