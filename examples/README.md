# Examples

普通示例选择便利 facade crate `kxed`，并使用 `App::new()` 自动完成的私有默认 assembly。`plugin-stack` 同时演示直接依赖独立 capability 和官方 plugin packages；仓库不限制应用或第三方只能使用 facade。增加进程只改变 capability 配置，不改变业务 API。

| Example | 产品表面 | 运行命令 |
| --- | --- | --- |
| `hello` | 最小 HTTP backend 和内置健康端点 | `cargo run --locked -p kxed-example-hello` |
| `full-backend` | HTTP、WebSocket、TCP、UDP、Task、Cron、Event、Presence 和指标 | `cargo run --locked -p kxed-example-full-backend` |
| `custom-tcp-framer` | 可替换且有界的业务 TCP framing | `cargo run --locked -p kxed-example-custom-tcp-framer` |
| `plugin-lifecycle` | custom Plugin 依赖图、state、managed task、drain 和 testing harness | `cargo test --locked -p kxed-example-plugin-lifecycle` |
| `plugin-stack` | ConfigRepository、Security、Session、Auth、Authz、Cache、Redis 和 SeaORM | `cargo run --locked -p kxed-example-plugin-stack` |
| `livewire-foundation` | 官方 Livewire 底座（单进程示例）：字段、morph、navigate、notify、upload 和 realtime | `cargo run --locked -p kxed-example-livewire-foundation` |
| `livewire-cluster` | Livewire 在 N>1 下的 Pinned 归址、跨节点代理、共享存储上传与 store 快照重挂 | `cargo xtask livewire-cluster-smoke` |

`plugin-stack` 是根 workspace member，使用根 `Cargo.lock`。它选择 `kxed` 的 App 便利表面，同时直接依赖并注册独立发布的官方 plugin packages。

`livewire-cluster` 是 `cargo xtask livewire-cluster-smoke` 的被测应用：门禁启动它的两个真实进程，验证 Pinned 归址转发、三段式共享存储上传，以及 owner 被 SIGKILL 后带 store 快照的重挂。直接 `cargo run` 它需要自行提供两套 Fabric 配置与共享上传目录。
