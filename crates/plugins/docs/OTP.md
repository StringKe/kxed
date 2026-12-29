# 一次性验证码与链接令牌

[官方插件](README.md)

手机号验证、邮箱绑定和密码重置可使用 `OtpPlugin`。默认由 `CachePlugin` 保存验证码，也可以实现 `OtpStore`。多实例需要共享存储。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "auth-otp",
    "cache-redis",
] }
```

下列字段均为默认值，按需在 `otp.toml` 中覆盖。`key_prefix` 一旦写进文件，框架就不再按应用名派生前缀，多个应用共用一套缓存时删掉这一行或各写各的值。多实例部署时按[缓存手册](CACHE.md#快速接入)配置共享 Redis。

```toml
# config/otp.toml
key_prefix = "kxed:otp"
default_lifetime = "5m"
default_cooldown = "60s"
default_max_attempts = 5
default_code_len = 6
```

注册 `CachePlugin` 与 `OtpPlugin` 后，在 Procedure 中通过 `ctx.otp()?` 签发和校验。验证码插件本身不要求 `AuthPlugin`。下面只展示验证码操作，受保护的提现接口还需要应用认证、手机号归属检查与真实短信投递。把验证码作为字符串传入，避免丢失开头的零。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::auth::otp::{AppCtxOtp, OtpFormat, OtpIssueOptions, OtpPlugin};
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use std::time::Duration;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct SendWithdrawalCode {
    #[garde(length(min = 1))]
    pub phone: String,
}

#[mutation(name = "withdraw.send_code", post = "/api/withdraw/send-code")]
pub async fn send_withdraw_code(ctx: &AppCtx, input: SendWithdrawalCode) -> Result<(), AppErr> {
    let phone = input.phone;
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

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct ConfirmWithdrawal {
    #[garde(length(min = 1))]
    pub phone: String,
    #[garde(length(min = 6, max = 6))]
    pub code: String,
}

#[mutation(name = "withdraw.confirm", post = "/api/withdraw/confirm")]
pub async fn confirm_withdraw(ctx: &AppCtx, input: ConfirmWithdrawal) -> Result<(), AppErr> {
    let verified = ctx.otp()?.verify("withdraw", &input.phone, &input.code).await?;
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

### 自定义存储

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::auth::otp::{OtpFormat, OtpIssueOptions, OtpPlugin, OtpStore};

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

验证码由操作系统的密码学随机源（`getrandom`）生成。抽取字符时，超出整除范围的随机值会丢弃重取（拒绝采样），字符集中每个字符出现的概率相同。

| 格式变体 | 说明与校验范围 | 大小写不敏感选项 |
| --- | --- | --- |
| `Numeric { len }` | 纯数字 `0-9`（默认 6 位），长度 `4..=128` | 支持 |
| `AlphanumericUpper { len }` | 避歧义大写字母与数字（剔除 `0/O/1/I/L`，31 字符），长度 `4..=128` | 支持（校验前折叠 ASCII 大写） |
| `Alphanumeric { len }` | 大小写字母与数字 `0-9A-Za-z`（62 字符），长度 `4..=128` | 支持 |
| `Custom { alphabet, len }` | 自定义可见 ASCII 字符集（至少 2 个不重复字符），长度 `4..=128` | 支持 |
| `UrlToken { bytes }` | Base64URL 无填充高熵链接令牌，字节数 `16..=64`（建议 32 字节） | 强制忽略（始终精确区分大小写） |

## 签发、验证与撤销

通过 `ctx.otp()?` 获取 `Arc<OtpService>`：

| 方法 | 行为说明 |
| --- | --- |
| `issue(purpose, target, options)` | 在指定 `purpose` 与 `target` 域下签发验证码；冷却期内返回 `OtpError::Cooldown { retry_after }`；冷却后重发覆盖旧记录并重置失败次数（旧码立即作废） |
| `verify(purpose, target, code)` | 成功返回 `OtpVerification` 并消费验证码。失败会累计次数，达到 `max_attempts` 后本次返回 `OtpError::Locked`，旧码随即失效 |
| `revoke(purpose, target)` | 幂等吊销当前有效验证码 |
| `inspect(purpose, target)` | 查询剩余有效期、已试次数、剩余尝试与剩余冷却（`OtpStatus`），不返回明文和哈希 |

### 验证失败和重新发送

`purpose` 需要 1 到 64 个可见 ASCII 字符。`target` 长度为 1 到 256 字节，不能包含控制字符或首尾空白。先在应用中统一手机号或邮箱的表示，再对签发、核验与撤销使用相同的值。验证码关联的元数据上限为 4096 字节。

| 情况 | 处理方式 |
| --- | --- |
| 目的或接收方不合法 | 在读写验证码记录前返回 `InvalidInput` |
| 已有有效记录，输入空码、超过 256 字节、含控制字符或内容错误 | 消耗一次尝试。用户清空输入框时，避免无意发起核验 |
| 已达到最大尝试次数 | 当次返回 `Locked`，后续提交即使正确也返回 `NotFound`。尚在冷却期的记录会保留冷却信息 |
| 有效期已过，重发冷却仍在继续 | 验证返回 `Expired`，重发仍需等待。记录被清除后验证返回 `NotFound` |
| 核验成功 | 本次消费记录。重复核验不能再次成功 |

`inspect` 可能返回剩余有效期为零、冷却仍未结束的状态。界面应分别显示剩余尝试和可重发时间。失败次数写回只使用原有剩余时间。可对照[状态转换实现](../src/auth/otp/decision.rs)与[并发性质测试](../src/auth/otp/tests/property.rs)。

## 安全保证

- 验证码只保存带独立 16 字节随机盐的摘要。摘要绑定用途与接收方，核验采用常量时间比较。存储记录仍包含接收方和业务元数据，限制读取权限并避免直接记录。
- **用途之间隔离**：同一 `target` 下，不同 `purpose`（如 `"login"` 与 `"withdraw"`）使用独立的键和摘要，为登录签发的验证码不能用来确认提现。
- 缓存键使用用途和接收方的 SHA-256 摘要，键名不会直接包含手机号或邮箱。`IssuedOtp` 与 `OtpRecord` 的调试输出隐藏验证码和摘要。
- **同一个码只能用一次**：默认 `CacheOtpStore` 在 `transact` 里依次使用进程内分片互斥锁和 `CacheLock` 分布式锁，写回时再比对原值（`Cache::compare_and_swap` / `Cache::remove_if_equal`）。即使锁租约在读写之间过期，旧持有者也会因为原值已变而写不进去，得到 `OtpError::Busy`。
- **自定义存储要保证原子性**：`OtpStore::transact` 没有默认实现。自定义存储要用数据库行锁、CAS、Lua 脚本或进程内互斥锁，让读、改、写成为一个原子操作，否则并发请求可能把同一个码验证两次。并发冲突时返回 `OtpError::Busy`。
- **防延长生命周期**：校验失败写回 `attempts` 时严格按剩余时长写入，不会延长原验证码有效期。

## 配置项

| 配置键 | 默认值 | 约束说明 |
| --- | --- | --- |
| `otp.key_prefix` | `"kxed:otp"` | 缓存键名前缀，`1..=128` 字节可见 ASCII（集群节点间要求一致）。没有显式写这一项且应用配置了名称或 slug 时，实际使用 `<slug>:otp` |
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
| `Busy` | 503 `otp_busy` | 锁等待超时 |
| `Store` | 503 `otp_store_unavailable` | 存储故障 |
| `Entropy` | 503 `random_unavailable` | 系统随机源不可用 |
| `Cache` | 沿用 `CacheError` | 见[缓存错误](../../../docs/reference/SPEC.md#插件错误) |

Prometheus 指标（同时提供 `service.metrics()` 读取进程内原子计数）：

- `kxed_otp_issue_total{outcome}`：`ok` / `cooldown` / `invalid` / `error`
- `kxed_otp_verify_total{outcome}`：`ok` / `invalid_code` / `locked` / `expired` / `not_found` / `invalid` / `error`
- `kxed_otp_revoke_total{outcome}`：`ok` / `error`
