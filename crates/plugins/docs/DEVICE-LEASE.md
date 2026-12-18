# 单账号设备租约

同一账户只能在一台设备操作时，按 `Uid` 申请租约。其他设备可查看持有者或请求接管。多进程部署需要共享缓存。

## 快速接入

`session-lease` 需要当前源码。下例假设应用与 `kxed` 仓库在同一父目录，路径和本地补丁见[源码接入](../../../docs/how-to/UPGRADING.md#在独立项目试用当前源码)。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = [
    "auth",
    "session-lease",
    "cache-redis",
] }
```

单进程测试可用默认内存缓存。多个实例需要共享租约时，分别配置 Redis 连接和缓存后端。

```toml
# config/redis.toml
url = "redis://127.0.0.1:6379"
```

```toml
# config/cache.toml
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

通过 `ctx.device_lease()?` 获取 `DeviceLease`。设备标识由应用定义，应从已验证的会话中取得，并能区分同一用户的不同设备。若两个客户端共用同一个标识，它们会被视为同一持有者。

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

### 断线后如何恢复

设备停止续期后，租约在最后一次成功写入的 `ttl` 到期时释放。其他设备仍需重新调用 `acquire`，因为这段时间可能已有新持有者。接管竞争返回 `Conflict` 时，重新查询 `holder`，让用户核对当前设备后再决定是否接管。

多实例必须共享同一[缓存后端](CACHE.md#配置)和命名空间。Redis 是一种选择。租约更新依赖缓存的原子比较并交换，键前缀为 `device-lease:<uid_hex>`。跨节点断开连接另依赖 `SharedConnectionControl`，通知失败不会撤销已经写入的租约。

验证时可用同一账号在两台设备申请租约。第二台先得到 `Taken`，接管后第一台用旧凭证续期应得到 `Lost`。再等待新租约过期，检查能否重新申请。写入关键数据前仍需核对操作权，避免旧请求在接管后完成。参见[设备租约实现](../src/session/lease.rs)。
