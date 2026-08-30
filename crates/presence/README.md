# kxed-presence

`kxed-presence` 是可独立依赖的 connection presence 与 fan-out runtime，提供 uid、connection、topic、push、broadcast 和 bounded outbound 合同。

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

composition root 负责 Fabric 的创建和最终关闭；`PresencePlugin` 负责 Presence runtime、reconcile task、drain 和 shutdown。

API 文档：https://docs.rs/kxed-presence
