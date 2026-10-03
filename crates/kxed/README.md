# kxed

`kxed` 是 one-binary Rust backend framework 的官方默认组合与便利 facade。应用可以用它在同一份代码中编写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、result dispatch、Event 和 Resident，也可以直接组合独立 capability 和 plugin crates。

`N=1` 是普通 backend 进程。增加相同进程只增加执行面，不改变 handler 或业务 API。成员、mesh、`NodeId`、steal、`tell` 和 `ask` 都不进入 `kxed::prelude`。

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

零环境变量时，HTTP、Fabric TCP 和 gossip UDP 都绑定 loopback，注册了 `on_tcp`、`on_udp` 的应用再绑定 loopback 上的业务 TCP、UDP 端口，可直接作为 N=1 backend 启动。多进程部署只设置私网 bind、advertise、seed，并通过 `server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 派生进程能力，应用代码不分叉。

框架提供有界 queue、明确的 `Reject`、Prometheus metrics、SIGINT/SIGTERM graceful shutdown，以及 NGINX、Caddy、EC2、Kubernetes Gateway API 和 Ingress 部署资产。完整规格、示例、性能门禁和部署清单随源码仓库交付。

`App::new()` 绑定 facade 私有默认 assembly。Presence、Event、Resident、唯一的 Task capability、runtime view、Mailbox 和 Transport 始终进入同一个 `PluginManager`；typed config 只改变 execution、scheduling 和公开连接 capability，不关闭当前 binary 的 declaration validation。只需共享一个业务对象时用 `App::provide(value)`，handler 与 plugin 按类型读取；需要管理数据库连接池、缓存或常驻 service 的生命周期时，可以使用 `kxed::plugin` 中的 custom `Plugin`、per-App typed state 和 managed task，也可以直接依赖 `kxed-core`、capability crate 与独立 plugin package 建立组合。依赖按拓扑顺序 build、start、ready，退出时按逆拓扑 drain、shutdown；async service/work task 必须 abort 并 join，显式 blocking operation 服从公开的不可抢占边界。
