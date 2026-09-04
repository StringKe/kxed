# kxed-presence

`kxed-presence` 是可独立依赖的 connection presence runtime，提供 uid route、connection binding、canonical owner 收敛与 bounded outbound sink 合同。

topic membership、`push` 与 `broadcast` 不属于本 crate：它们由上层 assembly 在 uid route 与 `FrameSink` 之上实现。本 crate 的公开面是 `ConnMap`、`PresenceRuntime`、`PresencePlugin`、`PresenceService`、`PresenceHandler`、`ClientFrame`、`FrameSink` 与 `FrameValidator`。

```toml
[dependencies]
kxed-presence = "0.1"
```

它直接依赖 `kxed-core` Plugin SPI 和 `kxed-fabric`，不要求 `kxed` facade。应用可以替换上层 transport，同时保留这套 presence 合同。

`PresencePlugin` 从 `AppState` 读取 composition root 提供的 `FabricHandle`，并提供只读的 `PresenceService`：

```rust
use kxed_core::plugin::PluginManager;
use kxed_fabric::FabricHandle;
use kxed_presence::{PresencePlugin, PresenceService};

# async fn assemble(fabric: FabricHandle) -> Result<(), Box<dyn std::error::Error>> {
let mut plugins = PluginManager::new();
plugins.provide(fabric.clone())?;
plugins.register(PresencePlugin::new())?;
plugins.boot().await?;

let service = plugins.app_state().require::<PresenceService>()?;
let runtime = service.runtime().clone();
plugins.shutdown().await?;
# fabric.shutdown().await;
# Ok(())
# }
```

composition root 负责 Fabric 的创建和最终关闭；`PresencePlugin` 负责 Presence runtime、reconcile task、drain 和 shutdown。drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`，持续 Busy 的对端不能吃掉整个退出预算。

`ConnMap::wire_drops()` 报告同一个 uid 上因为 wire 无法表示该帧而被单独跳过的 sink 次数。跳过是按 sink 降级：其余 sink 与跨节点扇出照常投递，调用方仍收到该 wire 的错误。

API 文档：https://docs.rs/kxed-presence
