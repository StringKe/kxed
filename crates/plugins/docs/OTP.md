# 通用一次性验证码与高熵令牌（OTP）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

提供与 `AuthPlugin` 完全解耦的通用一次性验证码与高熵链接令牌服务，适用于短信/邮件登录、资金提现确认、邮箱绑定、密码重置、团队邀请与魔法链接等任意业务场景。默认基于 `CachePlugin` 存储（自动继承进程内 Moka 与跨节点共享 Redis 后端），同时支持注入自定义 `OtpStore`（例如落库审计表）。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `auth-otp` 特性（生产多实例部署请同时开启 `cache-redis`；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["auth-otp"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "auth-otp",
    "cache-redis",
] }
```

在应用配置文件中配置 `[otp]`（均可省略以使用默认值；多实例部署需同时配置 `[cache] backend = "redis"` 与 `[redis]`）：

```toml
[otp]
key_prefix = "kxed:otp"
default_lifetime = "5m"
default_cooldown = "60s"
default_max_attempts = 5
default_code_len = 6
```

在应用中注册 `CachePlugin` 与 `OtpPlugin`（无需安装 `AuthPlugin`），并在业务 Procedure 中通过 `ctx.otp()?` 签发与校验：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::otp::{AppCtxOtp, OtpFormat, OtpIssueOptions, OtpPlugin};
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use serde_json::json;
use std::time::Duration;

#[mutation(name = "withdraw.send_code", post = "/api/withdraw/send-code")]
pub async fn send_withdraw_code(ctx: &AppCtx, phone: String) -> Result<(), AppErr> {
    let issued = ctx
        .otp()?
        .issue(
            "withdraw",
            &phone,
            OtpIssueOptions::new()
                .with_ttl(Duration::from_secs(300))
                .with_cooldown(Duration::from_secs(60))
                .with_format(OtpFormat::numeric(6))
                .with_metadata(json!({ "channel": "sms" })),
        )
        .await?;
    // 由业务侧通过短信或邮件网关投递 `issued.code`（切勿打印明文日志）。
    let _ = issued.code;
    Ok(())
}

#[mutation(name = "withdraw.confirm", post = "/api/withdraw/confirm")]
pub async fn confirm_withdraw(ctx: &AppCtx, phone: String, code: String) -> Result<(), AppErr> {
    let verified = ctx.otp()?.verify("withdraw", &phone, &code).await?;
    let _metadata = verified.metadata;
    Ok(())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .run()
        .await
}
```

子 crate 独立接入与自定义存储注入示例：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::otp::{OtpFormat, OtpIssueOptions, OtpPlugin, OtpStore};

fn with_custom_store<S: OtpStore>(store: S) -> OtpPlugin {
    // 注入自定义 OtpStore 后不再强依赖 CachePlugin。
    OtpPlugin::new().with_store(store)
}

fn invite_options() -> OtpIssueOptions {
    OtpIssueOptions::new()
        .with_format(OtpFormat::alphanumeric_upper(8))
        .with_case_insensitive(true)
}
```

## 编码格式 `OtpFormat`

所有格式均采用操作系统 CSPRNG（`getrandom`）生成，并对字符集抽样采用拒绝采样（rejection sampling）彻底消除模偏差（modulo bias）：

| 格式变体 | 说明与校验范围 | 大小写不敏感选项 |
| --- | --- | --- |
| `Numeric { len }` | 纯数字 `0-9`（默认 6 位），长度 `4..=128` | 支持 |
| `AlphanumericUpper { len }` | 避歧义大写字母与数字（剔除 `0/O/1/I/L`，31 字符），长度 `4..=128` | 支持（校验前折叠 ASCII 大写） |
| `Alphanumeric { len }` | 大小写字母与数字 `0-9A-Za-z`（62 字符），长度 `4..=128` | 支持 |
| `Custom { alphabet, len }` | 自定义可见 ASCII 字符集（至少 2 个不重复字符），长度 `4..=128` | 支持 |
| `UrlToken { bytes }` | Base64URL 无填充高熵链接令牌，字节数 `16..=64`（建议 32 字节） | 强制忽略（始终精确区分大小写） |

## 核心操作方法

通过 `ctx.otp()?` 获取 `Arc<OtpService>`：

| 方法 | 行为说明 |
| --- | --- |
| `issue(purpose, target, options)` | 在指定 `purpose` 与 `target` 域下签发验证码；冷却期内返回 `OtpError::Cooldown { retry_after }`；冷却后重发覆盖旧记录并重置失败次数（旧码立即作废） |
| `verify(purpose, target, code)` | 持锁原子校验并消费验证码；成功立即删除并返回 `OtpVerification`（防并发双花）；错误累加计数，达到 `max_attempts` 立即删除并返回 `OtpError::Locked` |
| `revoke(purpose, target)` | 幂等吊销当前有效验证码 |
| `inspect(purpose, target)` | 查询剩余有效期、已试次数、剩余尝试与剩余冷却（`OtpStatus`），绝不返回明文与哈希 |

## 安全保证

- **不存明文**：仅持久化 `SHA-256("kxed-otp-v1\0" || purpose || "\0" || target || "\0" || salt || "\0" || normalized_code)`，每次签发生成独立 16 字节随机盐，比对使用 `subtle::ConstantTimeEq` 常量时间比较。
- **域严格隔离**：同一 `target` 下不同 `purpose`（如 `"login"` 与 `"withdraw"`）键空间与摘要域完全独立，严禁跨场景串用。
- **防键注入与 PII 泄露**：缓存键名经 `SHA-256("kxed-otp-key-v1\0" || purpose || "\0" || target)` 映射为定长十六进制摘要，手机号、邮箱等原始目标标识绝不出现在 Redis 键名中；`IssuedOtp` 与 `OtpRecord` 的 `Debug` 输出自动隐藏明文与摘要。
- **并发防双花**：默认 `CacheOtpStore` 通过进程内分片互斥、`CacheLock` 分布式锁与乐观原子提交（`Cache::compare_and_swap` / `Cache::remove_if_equal`）三重保护 `transact` 临界区；即便读写之间越过锁租约期限，旧持有者提交时也会因原值不匹配被拒绝（返回 `OtpError::Busy`），彻底杜绝并发验证双花与旧记录覆写。
- **自定义存储原子性要求**：`OtpStore::transact` 为必需实现的 trait 方法（不提供非原子默认实现），业务注入自定义 `OtpStore` 时必须通过数据库行锁、CAS、Lua 脚本或进程内互斥锁等原语显式提供原子读-改-写保证，并发冲突时返回 `OtpError::Busy`。
- **防延长生命周期**：校验失败写回 `attempts` 时严格按剩余时长写入，不会延长原验证码有效期。

## 配置项

| 配置键 | 默认值 | 约束说明 |
| --- | --- | --- |
| `otp.key_prefix` | `"kxed:otp"` | 缓存键名前缀，`1..=128` 字节可见 ASCII（集群节点间要求一致） |
| `otp.default_lifetime` | `"5m"` | 默认验证码有效期，范围 `1s..=24h` |
| `otp.default_cooldown` | `"60s"` | 默认同目标重发冷却时长，`0s` 表示关闭冷却，范围 `0s..=24h` |
| `otp.default_max_attempts` | `5` | 默认最大失败尝试次数，范围 `1..=100` |
| `otp.default_code_len` | `6` | 默认纯数字验证码长度，范围 `4..=128` |

## 错误码与指标

所有 `OtpError` 均可直接经 `?` 转为 `AppErr`：

| 错误变体 | HTTP 状态码与错误码 | 触发原因 |
| --- | --- | --- |
| `InvalidInput` / `InvalidFormat` | 400 `otp_invalid_input` / `otp_invalid_format` | 输入域、元数据或格式参数不合法 |
| `InvalidCode { remaining_attempts }` | 400 `otp_invalid_code` | 验证码不匹配，可据此提示剩余可试次数 |
| `NotFound` | 404 `otp_not_found` | 验证码不存在、已消费、已吊销或已达上限被清理 |
| `Expired` | 410 `otp_expired` | 验证码已超过有效期 |
| `Cooldown { retry_after }` | 429 `otp_rate_limited` | 处于发送冷却期内，需等待 `retry_after` 后重试 |
| `Locked` | 429 `otp_attempts_exhausted` | 连续错误达到 `max_attempts`，当前验证码已立即作废 |
| `Busy` / `Store` / `Entropy` / `Cache` | 503（或沿用 `CacheError`） | 锁等待超时、存储故障或系统随机源不可用 |

Prometheus 指标（同时提供 `service.metrics()` 读取进程内原子计数）：

- `kxed_otp_issue_total{outcome}`：`ok` / `cooldown` / `invalid` / `error`
- `kxed_otp_verify_total{outcome}`：`ok` / `invalid_code` / `locked` / `expired` / `not_found` / `invalid` / `error`
- `kxed_otp_revoke_total{outcome}`：`ok` / `error`
