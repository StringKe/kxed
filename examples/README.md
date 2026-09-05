# Examples

普通示例选择便利 facade crate `kxed`，并使用 `App::new()` 自动完成的私有默认 assembly。`full-backend` 与 `plugin-stack` 同时演示直接依赖独立 capability 和官方 plugin packages；仓库不限制应用或第三方只能使用 facade。增加进程只改变 capability 配置，不改变业务 API。

| Example | 产品表面 | 运行命令 |
| --- | --- | --- |
| `hello` | 最小 HTTP backend 和内置健康端点 | `cargo run --locked -p kxed-example-hello` |
| `full-backend` | HTTP、WebSocket、TCP、UDP、Task、Cron、Event、Presence、游戏房间 Resident（`tick` 周期结算 + `TaskAffinity` 同进程结算 Task）和指标 | `cargo run --locked -p kxed-example-full-backend` |
| `custom-tcp-framer` | 可替换且有界的业务 TCP framing | `cargo run --locked -p kxed-example-custom-tcp-framer` |
| `plugin-lifecycle` | custom Plugin 依赖图、state、managed task、drain 和 testing harness | `cargo test --locked -p kxed-example-plugin-lifecycle` |
| `plugin-stack` | ConfigRepository、Security、Session、Auth、Authz、Cache、Redis 和 SeaORM | `cargo run --locked -p kxed-example-plugin-stack` |
| `livewire-foundation` | 官方 Livewire 底座（单进程示例）：字段、声明式校验与提交面、morph、navigate、notify、upload、realtime、表格（筛选面板、列显隐、分组、汇总行）、只读详情、仪表盘，以及三个编辑器字段（`/editors`）、面板骨架与导航（`/panel`）和 Resource 四页（`/notes`） | `cargo run --locked -p kxed-example-livewire-foundation` |
| `livewire-custom-field` | 第三方扩展路径：example crate 自定义字段类型与主题槽位，不改框架源码 | `cargo run --locked -p kxed-example-livewire-custom-field` |
| `livewire-cluster` | Livewire 在 N>1 下的 Pinned 归址、跨节点代理、push 跨进程扇出、共享存储上传与 store 快照重挂 | `cargo xtask livewire-cluster-smoke` |

`full-backend` 的 `src/rooms.rs` 是有状态长期实体的目标形态：`#[resident(tick = "1s")]` 的房间在 owner 进程上周期封盘，封盘提交的结算 Task 用 `TaskOptions::with_affinity` 声明与房间同一个放置 key，因此落在同一个进程回写房间状态；HTTP handler 与结算 Task 都不写重试循环，成员变化窗口由 `residents.call_retry` 吸收。`N=1` 与 `N>1` 下各自会发生什么写在 [`examples/full-backend/README.md`](full-backend/README.md)。

`livewire-foundation` 的 `/editors` 页把 RichText、CodeEditor 与 MarkdownEditor 各放一个，Markdown 预览在服务端渲染因此跟着 live 往返走；`/panel` 页在 `mount` 里 await 一次导航裁剪，render 只读那份快照；`/notes` 是 Resource 四页骨架，数据源是进程内集合。12 条路由逐页看什么写在 [`examples/livewire-foundation/README.md`](livewire-foundation/README.md)。通知渲染器、仪表盘骨架与账户域组件仍没有对应的 example，它们的合同写在 [`docs/LIVEWIRE.md`](../docs/LIVEWIRE.md) 第 3.4 到 3.7 节，覆盖由 `kxed-livewire-sdui` 自己的测试给出。

`livewire-custom-field` 的 `src/rating.rs` 用 `SchemaComponent`、`Field` 与 `field_builders!` 三个公开物定义框架里不存在的 `Rating` 字段，扩展点与断言写在 [`examples/livewire-custom-field/README.md`](livewire-custom-field/README.md)。

`plugin-stack` 是根 workspace member，使用根 `Cargo.lock`。它选择 `kxed` 的 App 便利表面，同时直接依赖并注册独立发布的官方 plugin packages。

`livewire-cluster` 是 `cargo xtask livewire-cluster-smoke` 的被测应用：门禁启动它的两个真实进程，验证 Pinned 归址转发、三段式共享存储上传、`runtime.push` 从一个进程扇出到另一个进程持有的 WebSocket，以及 owner 被 SIGKILL 后带 store 快照的重挂。七条断言与可直接抄的双进程运行命令写在 [`examples/livewire-cluster/README.md`](livewire-cluster/README.md)。

直接 `cargo run` 它需要自行提供两套 Fabric 配置，并用 `KXED_EXAMPLE_SHARED_DIR` 指定上传目录。该变量没有默认值：N>1 下 `UploadHandler` 必须写全集群可读的共享存储，相对路径会让每个进程各写自己的 CWD，上传返回成功但另一个进程读不到，因此未设置时进程直接拒绝启动。`/cluster-broadcast` 路由只为门禁存在，它触发一次面向 `cluster:broadcast` topic 的 `push`，页面在 `mount` 时订阅该 topic。
