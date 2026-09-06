---
type: references
name: toolchain
description: xtask 子命令、单测调用方式、example 运行命令与零配置默认端口
---

## xtask

`cargo xtask` 是 `.cargo/config.toml` 中 `run --quiet -p xtask --` 的 alias。

```text
code-shape                    文件行数与注释块门禁
package                       打 .crate 并在仓库外编译 facade consumer 与 direct plugin consumer
default-process-smoke         空环境启动真实 example 进程，验证默认端口、全协议和 SIGTERM 退出
livewire-cluster-smoke        两个真实进程验证 Pinned 归址转发、共享存储上传与 owner SIGKILL 后的重挂
task-cluster-smoke            两个真实进程验证非 coordinator 的 Task lookup/status/result/cancel、coordinator SIGKILL 后的 owner 不可达，以及 Cron 跨进程取消后不复活与同内容重建
protocol-smoke --http-port <p> --tcp-port <p> --udp-port <p> [--host <h>] [--http-host <h>] [--public-only] [--management-port <p>] [--public-metrics-denied] [--wait-for-cron] [--min-mapper-pids <n>]
compose-contract              Docker Compose 静态合同，含 split 的 PSK 引用与运维端口隔离
ec2-env-contract              EC2 environment 文件合同，含 N>1 preset 的 fabric.placement.quorum 与 seeds 配对、PSK 只经 KXED_CONFIG_DIR 注入
kustomize-contract <overlay>  Kustomize overlay 合同，含 quorum 与 seeds 配对、滚动策略与 quorum 的静态不变量
yaml-parse <path>...          YAML 解析检查
```

`default-process-smoke` 用空环境启动 `examples/full-backend` 和 `examples/hello` 子进程，因此验证的是零配置默认值，不受调用者 shell 中 `KXED_*` 影响。它要求默认端口在运行前可用，随后检查 `kxed_fabric_live_nodes` 为 1、`kxed_fabric_sessions` 为 0，并要求两个进程收到 SIGTERM 后 20 秒内以 code 0 退出。

## 单个测试

integration test 集中在 `crates/kxed/tests/`、`crates/task/tests/` 和 `crates/resident/tests/`；`crates/core`、`crates/event`、`crates/presence` 各有单个 tests 文件，`crates/fabric`、`plugins/*` 与 `tools/xtask` 使用内联 `#[cfg(test)]`。

```bash
cargo test --locked -p kxed --test task_plugin
cargo test --locked -p kxed --test resident_plugin
cargo test --locked -p kxed --all-features --test livewire -- <filter> --nocapture
cargo test --locked -p kxed-task <filter>
cargo test --locked -p kxed-resident <filter>
cargo test --locked -p xtask code_shape
```

## Example

| Example | 运行命令 |
|---|---|
| `hello` | `cargo run --locked -p kxed-example-hello` |
| `full-backend` | `cargo run --locked -p kxed-example-full-backend` |
| `custom-tcp-framer` | `cargo run --locked -p kxed-example-custom-tcp-framer` |
| `plugin-lifecycle` | `cargo test --locked -p kxed-example-plugin-lifecycle` |
| `plugin-stack` | `cargo run --locked -p kxed-example-plugin-stack` |
| `livewire-foundation` | `cargo run --locked -p kxed-example-livewire-foundation` |
| `livewire-custom-field` | `cargo run --locked -p kxed-example-livewire-custom-field` |
| `livewire-cluster` | `cargo xtask livewire-cluster-smoke` |
| `full-backend`（N=2） | `cargo xtask task-cluster-smoke` |

零配置默认端口：HTTP `8080`、TCP `9443`、UDP `9444`、Fabric cluster `7900`、gossip `7901`，全部绑定 loopback。`server.management.bind` 默认为空；配置后 `/healthz`、`/readyz`、`/metrics` 移到该端口，`protocol-smoke` 用 `--management-port` 从那里取 readiness 与 metrics，并断言公网端口对这三个路径返回 404。

## CI 分工

`.github/workflows/ci.yml` 的 rust job 按 `verification-gates` 的顺序运行其中除 `cargo test -p kxed-example-plugin-stack`、`deploy/compose/validate.sh` 与 `tests/deploy/static.sh` 之外的命令，`kxed-example-plugin-stack` 由 workspace test 覆盖；image job 用真实 image 运行 `tests/deploy/container-smoke.sh`、`tests/deploy/ec2-proxy-smoke.sh` 与 `deploy/compose/smoke.sh`；security job 与 rust、image job 并列，执行依赖 advisory 门禁：先运行 reachability gate 证明被 ignore 的 `rkyv@0.7.46` 在 all-features、all-targets product graph 无 active path，再运行 `cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235`。
