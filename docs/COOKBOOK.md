# 场景配方

本文汇总 8 个典型复杂业务场景在 kxed 中的标准组合写法。常规增删改查接口直接写成 [Procedure](PROCEDURE.md)；遇到跨重启倒计时、指定时区整点任务、第三方容器嵌入、Webhook 跨重投幂等、高频大榜单推送、单设备互斥操作或双人复核审批时，按下表定位对应配方即可。

| 业务场景 | 组合能力 | 核心要点 |
| --- | --- | --- |
| [跨重启倒计时与整点结算](#倒计时与整点结算) | `Resident` + 数据库 | 设 `idle = "0s"` 防空闲回收，落库保存绝对截止时刻而非内存累加秒数 |
| [节点启动或接管后立即恢复实体](#进程重启后自动重建) | `App::resident_roster::<R>` | 提供待恢复 key 清单，放置视图变化时自动唤醒本机归属实例 |
| [按指定时区整点开赛且不补跑过期场次](#按-ist-整点开赛) | `Cron` + `CronMisfire::Skip` | 表达式首段写 `CRON_TZ=...`，错过策略改为 `Skip` 防停机恢复后误开旧场次 |
| [页面嵌入第三方 Mini App 容器](#页面被-mini-app-嵌入) | `Livecell` CSP + Bearer WS | 覆盖 `livecell.content_security_policy` 的 `frame-ancestors`，用 `bearer.<token>` 子协议鉴权 |
| [入站 Webhook 跨重投幂等去重](#webhook-按业务-id-去重) | `VerifiedWebhook<S>` + `Cache` | 验签后取报文内的业务事件 ID 经 `insert_if_absent` 去重，防重投换时间戳穿透 |
| [高频大体积榜单增量推送](#榜单只推变化) | `Presence` `broadcast` | 服务端合并变更后只推增量或 `state_version`，避免触发单帧 64 KiB 上限丢包 |
| [单账号多端在线互斥操作权](#同一账号只有一台设备能操作) | `device_lease` + Redis `Cache` | 主控端 `acquire` / `renew` 续租，切设备调 `takeover` 抢占并踢出旧连接 |
| [管理后台双人复核审批](#双人复核) | `Fly` Action + `#[audit(history)]` | 服务端校验审批人 `viewer != 提交人` 并重读当前状态，同事务记录变更历史 |

## 有状态实体

### 倒计时与整点结算

房间倒计时或拍卖截标实体应将**绝对截止时刻**存入数据库，并在 `#[resident]` 上显式声明 `idle = "0s"` 关闭默认 5 分钟空闲回收：

<!-- 不编译：示意倒计时 Resident 声明与绝对截止时刻判定，load_deadline 与 settle 由业务实现 -->
```rust,ignore
use kxed::prelude::*;

#[resident(idle = "0s", tick = "1s")]
pub struct AuctionRoom {
    lot_id: i64,
    ends_at: kxed::audit::DateTimeUtc,
}

impl Resident for AuctionRoom {
    type Key = i64;

    async fn activate(lot_id: i64, ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let ends_at = load_deadline(ctx.app(), lot_id).await?;
        Ok(Self { lot_id, ends_at })
    }

    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        if kxed::audit::now() >= self.ends_at {
            settle(ctx.app(), self.lot_id).await?;
            ctx.stop();
        }
        Ok(())
    }
}
```

- **`tick` 不延长空闲寿命**：只有外部 `call` / `cast` 才会推进空闲截止点，未设 `idle = "0s"` 的实体会在无外部请求 5 分钟后被回收。
- **热点实体并发边界**：单个实体同时排队的远端 `call` 上限为 4 个（第 5 个立即返回 `Busy`），超高频写入请按桶分片并避免阻塞同一节点其他实体，详见 [Resident 周期回调](../capabilities/resident/docs/RESIDENT.md#31-周期回调-tick)。

### 进程重启后自动重建

默认情况下，`Resident` 采用按需冷激活（首次收到外部调用才运行 `activate`）。对于倒计时或上游订阅这类「一拿到归属就必须立刻运转」的实体，在 `App` 启动时注册 `resident_roster`：

<!-- 不编译：示意注册待自动唤醒的活跃房间主键查询闭包 -->
```rust,ignore
App::new()
    .resident::<AuctionRoom>()
    .resident_roster::<AuctionRoom>(|ctx| Box::pin(async move {
        load_open_lot_ids(&ctx).await
    }))
```

进程启动及每次集群放置视图变更时，框架会自动筛选出归属本机且尚未激活的 key 并调用 `ensure_active()`（失败记 warn 并在下次视图变更时重试），详见 [获得归属后重建](../capabilities/resident/docs/RESIDENT.md#54-获得归属后重建)。

## 定时任务

### 按 IST 整点开赛

跨时区准点开赛任务直接在 Cron 表达式首段声明 IANA 时区（内置时区表随 binary 打包，不依赖宿主机 `zoneinfo`），并将错过触发策略设为 `CronMisfire::Skip`：

<!-- 不编译：示意绑定印度标准时间与跳过停机期间错过场次的 Cron 注册 -->
```rust,ignore
App::new().cron(
    CronSchedule::new("CRON_TZ=Asia/Kolkata 0 0 18-23 * * *")
        .misfire(CronMisfire::Skip),
    OpenMatchRound,
)
```

> [!IMPORTANT]
> `CronMisfire` 默认值为 `Latest`（停机恢复后补跑最近一次错过的触发）。准点开赛或限时抢购场景务必显式设为 `Skip`，防止故障恢复后在非整点误开已过期的场次，详见 [Cron 时区与错过策略](../capabilities/task/docs/TASK.md#cron-表达式时区与-day-of-week)。

## 对外接口

### 页面被 Mini App 嵌入

将 Livecell 页面嵌入第三方宿主 WebView 或 iframe 时，需放开页面专属 CSP 的 `frame-ancestors`，并在无第三方 Cookie 环境下改用 Bearer 子协议握手：

1. **放行宿主嵌入域名**：在配置中覆写 `livecell.content_security_policy` 的 `frame-ancestors` 为宿主域名（全站 `security.headers.content_security_policy` 仅在响应无 CSP 头时兜底，Livecell 页面自带策略优先，见 [配置参考](CONFIGURATION.md)）。
2. **WebSocket 免 Cookie 鉴权**：客户端升级请求携带 `Sec-WebSocket-Protocol: bearer.<token>`，服务端验证通过后固定回显 `kxed.bearer`，详见 [WebSocket 教程](guide/03-websocket.md)。

### Webhook 按业务 id 去重

第三方平台超时重投时常会重新签名并更换时间戳，导致基于签名的 `VerifiedWebhook::replay_key()` 发生变化（仅 Standard Webhooks 的已签 `webhook-id` 跨重投恒定）。跨重投严格幂等应提取报文内的**业务事件 ID** 写入缓存或唯一索引占位：

<!-- 不编译：示意验签后按第三方业务事件 ID 在共享缓存中占位去重 -->
```rust,ignore
use std::time::Duration;

async fn stripe_hook(ctx: AppCtx, hook: VerifiedWebhook<StripeWebhook>) -> Result<(), AppErr> {
    let event: StripeEvent = hook.json()?;
    let key = format!("stripe:event:{}", event.id);
    if !ctx.cache()?.insert_if_absent(&key, b"1", Duration::from_secs(72 * 3600)).await? {
        return Ok(());
    }
    process_stripe_event(&ctx, event).await
}
```

签名校验与重放窗口细节见 [crypto Webhook 说明](../crates/core/src/crypto/README.md#webhook)。

## 实时推送

### 榜单只推变化

高频刷新的大体积排行榜切勿每次广播完整数组，应在服务端合并窗口变更后只推送增量条目或单调递增的 `state_version`：

- **客户端增量追平**：客户端收到 `state_version` 连续时直接合并增量；发现版本号跳变或刚重连时再调一次 `#[query]` 拉取最新全量快照。
- **单帧 64 KiB 硬上限**：最终编码超过 65536 字节的广播帧会被跳过该连接并累加 `kxed_connection_wire_drop_total` / `kxed_topic_wire_drop_total`，调用方收到 `TooLarge`（其余正常连接与跨节点扇出不受阻断），详见 [Presence 广播合同](../capabilities/presence/docs/PRESENCE.md#1-presencepush-和-broadcast)。

## 多端协同

### 同一账号只有一台设备能操作

允许同一账号多台设备同时在线观看、但仅限一台主控设备执行操作时，启用 `device-lease` 插件配合 Redis 缓存管理租约：

<!-- 不编译：示意主控设备抢占操作权并踢出旧设备连接 -->
```rust,ignore
use std::time::Duration;

async fn claim_control(ctx: &AppCtx, uid: &str, device_id: &str) -> Result<(), AppErr> {
    let previous = ctx.device_lease()?.takeover(uid, device_id, Duration::from_secs(30)).await?;
    if previous.is_some() {
        let _ = ctx.disconnect_user(uid, CloseReason::PolicyViolation);
    }
    Ok(())
}
```

- **续租与崩溃释放**：主控端在心跳中调用 `renew` 续期；设备断网或崩溃后租约在 `ttl` 到期后自动释放，其他设备即可 `acquire` 接手。
- **集群后端要求**：多进程部署必须设置 `cache.backend = "redis"`，详见 [device-lease 说明](../plugins/device-lease/README.md)。

## Fly 后台

### 双人复核

Fly 不锁死固定工作流引擎，双人复核（四眼原则）直接通过资源状态列、自定义 `ResourceAction` 与 `#[audit(history)]` 组合落地：

```mermaid
flowchart LR
    d["draft（草稿）"] -- "提交动作：记录 submitted_by" --> p["pending（待复核）"]
    p -- "审批动作：核对 viewer.id != submitted_by" --> a["approved（已生效）"]
```

落地时守住三条服务端边界（详见 [Fly 应用层](../plugins/livecell/fly/docs/FLY.md) 与 [Fly 设计规范](../plugins/livecell/fly/docs/FLY-DESIGN.md)）：

- **服务端强校验双人异同**：审批动作内从 `Viewer` 读取当前管理员 ID，与记录上的提交人相同则直接返回 403，切勿仅靠界面隐藏按钮。
- **重读当前状态防并发重入**：打开抽屉与提交审批时都在事务内核对当前状态仍为 `pending`（或配合乐观锁 `#[lock_version]`），防止两人同时点通过。
- **全链路留痕**：在实体上开启 `#[audit(history)]` 或调用 `audit::record`，将提交人与复核人同事务写入 `kxed_audit_log`。
