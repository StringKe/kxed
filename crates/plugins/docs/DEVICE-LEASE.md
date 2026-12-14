# 单账号设备租约

同一账户只能在一台设备操作时，按 `Uid` 申请租约。其他设备可查看持有者或请求接管。多进程部署需要共享缓存。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "auth",
    "session-lease",
    "cache-redis",
] }
```

在应用配置文件中将缓存设为共享 Redis（单进程测试可用默认 `memory`）：

```toml
[redis]
url = "redis://127.0.0.1:6379"

[cache]
backend = "redis"
```

在应用中注册 `CachePlugin` 与 `DeviceLeasePlugin`，并在业务 Procedure 中按当前身份 `Uid` 申请或接管操作权：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::session::{AppCtxDeviceLease, DeviceLeasePlugin};
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
#[garde(allow_unvalidated)]
pub struct StartRound {
    pub device: String,
}

#[mutation(name = "rounds.start", post = "/api/rounds/start")]
pub async fn start_round(ctx: &AppCtx, input: StartRound) -> Result<String, AppErr> {
    let uid = ctx.require_identity().await?.uid();
    let lease = ctx
        .device_lease()?
        .acquire(&uid, &input.device, Duration::from_secs(60))
        .await?;
    Ok(lease.device().to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .run()
        .await
}
```

## 申请、续期和接管

通过 `ctx.device_lease()?` 获取 `DeviceLease` 句柄（`device` 字符串为应用自定义的设备标识）：

| 方法 | 行为说明 |
| --- | --- |
| `acquire(uid, device, ttl)` | 无人持有时获取租约；本设备已持有时直接续期；其他设备正持有时返回 `DeviceLeaseError::Taken { holder }` |
| `renew(&lease, ttl)` | 仅当租约仍归本设备持有时延长 `ttl`，已被抢占或过期则返回 `DeviceLeaseError::Lost` |
| `takeover(uid, device, ttl)` | 接收 `&Uid`，成功返回新 `Lease`。无人持有时申请，同设备持有时续期，其他设备持有时尝试原子切换 |
| `holder(uid)` | 查询当前持有操作权的设备标识，无人持有或已过期返回 `Ok(None)` |

切换持有者后，框架尝试按 UID 发送 `device.lease.taken`，并在有连接控制器时调用 `disconnect_user`。同一 UID 的所有连接都可能断开，包括发起接管的设备。客户端重连后要重新确认持有者。

## 错误码与运行期边界

所有 `DeviceLeaseError` 变体均可直接用 `?` 转为 `AppErr`：

| 错误变体 | HTTP 状态码与错误码 | 触发原因与客户端处理 |
| --- | --- | --- |
| `Taken { holder }` | 409 `device_lease_taken` | 其他设备正持有有效租约；前端可提示用户是否调用 `takeover` 接管 |
| `Lost` | 409 `device_lease_lost` | 续期时租约已过期或已被其他设备接管；纯 HTTP 客户端在下一次续期/操作时据此退出操作态 |
| `Conflict` | 409 `device_lease_conflict` | 两台新设备在同一瞬间并发 `takeover` 触发 CAS 冲突；重读后重试即可 |
| 缓存后端错误 | 沿用 `CacheError`（503/504 等） | 底层 Redis 超时或不可用 |

部署与容灾说明：

- **失联自动释放**：持有设备断网或客户端闪退后，最多等待一个 `ttl` 自然过期，其他设备即可无阻碍 `acquire`。
- **多实例共享要求**：多实例部署必须将 `cache.backend` 设为 `"redis"`，使租约与跨节点 WebSocket 踢线（经 Presence `SharedConnectionControl`）全集群一致生效。租约键前缀为 `device-lease:<uid_hex>`。
