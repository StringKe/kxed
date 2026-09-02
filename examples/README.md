# Examples

普通示例选择便利 facade crate `kxed`，并使用 `App::new()` 自动完成的私有默认 assembly。`plugin-stack` 同时演示直接依赖独立 capability 和官方 plugin packages；仓库不限制应用或第三方只能使用 facade。增加进程只改变 capability 配置，不改变业务 API。

| Example | 产品表面 | 运行命令 |
| --- | --- | --- |
| `hello` | 最小 HTTP backend 和内置健康端点 | `cargo run --locked -p kxed-example-hello` |
| `full-backend` | HTTP、WebSocket、TCP、UDP、Job、Cron、Event、Presence 和指标 | `cargo run --locked -p kxed-example-full-backend` |
| `custom-tcp-framer` | 可替换且有界的业务 TCP framing | `cargo run --locked -p kxed-example-custom-tcp-framer` |
| `plugin-lifecycle` | custom Plugin 依赖图、state、managed task、drain 和 testing harness | `cargo test --locked -p kxed-example-plugin-lifecycle` |
| `plugin-stack` | ConfigRepository、Security、Session、Auth、Authz、Cache、Redis 和 SeaORM | `cargo run --locked -p kxed-example-plugin-stack` |
| `livewire-foundation` | 官方 Livewire 底座（单进程示例）：字段、morph、navigate、notify、upload 和 realtime | `cargo run --locked -p kxed-example-livewire-foundation` |

`plugin-stack` 是根 workspace member，使用根 `Cargo.lock`。它选择 `kxed` 的 App 便利表面，同时直接依赖并注册独立发布的官方 plugin packages。
