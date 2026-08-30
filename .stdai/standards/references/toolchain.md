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
protocol-smoke --http-port <p> --tcp-port <p> --udp-port <p> [--host <h>] [--http-host <h>] [--public-only] [--public-metrics-denied] [--wait-for-cron] [--min-mapper-pids <n>]
compose-contract              Docker Compose 静态合同
ec2-env-contract              EC2 environment 文件合同
kustomize-contract <overlay>  Kustomize overlay 合同
yaml-parse <path>...          YAML 解析检查
```

`default-process-smoke` 用空环境启动 `examples/full-backend` 和 `examples/hello` 子进程，因此验证的是零配置默认值，不受调用者 shell 中 `KXED_*` 影响。它要求默认端口在运行前可用，随后检查 `live_nodes=1`、`sessions=0`，并要求两个进程收到 SIGTERM 后 20 秒内以 code 0 退出。

## 单个测试

integration test 集中在 `crates/kxed/tests/` 和 `crates/task/tests/`；`plugins/*` 与 `tools/xtask` 使用内联 `#[cfg(test)]`。

```bash
cargo test --locked -p kxed --test task_plugin
cargo test --locked -p kxed --all-features --test livewire -- <filter> --nocapture
cargo test --locked -p kxed-task <filter>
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

零配置默认端口：HTTP `8080`、TCP `9443`、UDP `9444`、Fabric cluster `7900`、gossip `7901`，全部绑定 loopback。
