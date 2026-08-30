# kxed-plugin-auth

`kxed-plugin-auth` 是基于 `jsonwebtoken` 与 RustCrypto Argon2 的 authentication plugin。它直接实现 `kxed_core::plugin::Plugin`，应用可以独立依赖、与第三方 plugin 组合或替换它，不要求经过 `kxed` facade。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-auth = "0.1"
```

`AuthPlugin` 在 `HttpStage::Authentication` 安装一次 middleware，并在 `AppState` 发布 `PasswordVerifier`。使用 `kxed` 组装包时，`kxed::plugins::auth` 只是同一 package 的便利 re-export。

## HTTP authentication

JWT 开启后，plugin 使用固定 issuer、audience、algorithm 与 verification key 校验 bearer token，再把 `sub`、可选 tenant claim 和 metadata claims 编译为 framework `Identity`。HTTP 与独立 WebSocket upgrade graph 使用同一套 path policy。最长匹配规则获胜，`/api` 只匹配 `/api` 与 `/api/...`，不匹配 `/apix`。

`default_policy` 默认为 `anonymous`，因此安装 plugin 本身不会隐式保护路由。需要保护的应用应设为 `required`，再用 `anonymous_paths` 明确列出登录、health 和 metrics 等公开入口；也可以保持默认值并用 `required_paths` 精确保护部分路由。required 路由缺少或携带无效凭据时返回 `401`，重复 bearer header 或与上游 identity 冲突时返回 `400`，缺少 framework `RequestContext` 时返回 `503`。

请求热路径借用 `RequestContext`，并用 `has_identity()` 检查身份存在性，不 clone context 或 identity。JWT payload 大小先受 `max_bearer_bytes` 限制；claim 字符串随后受 framework `Identity` 的 subject、tenant 与 metadata 上限约束。

## Config

| key | default | contract |
|---|---:|---|
| `auth.default_policy` | `anonymous` | `anonymous` 或 `required` |
| `auth.anonymous_paths` | `[]` | 与 required path 合计最多 64 条，每条最多 256 bytes |
| `auth.required_paths` | `[]` | 绝对 path prefix，不含 query、fragment 或结尾 `/` |
| `auth.max_bearer_bytes` | `8192` | `128..=16384` |
| `auth.password.max_concurrency` | `4` | `1..=32` |
| `auth.password.max_password_bytes` | `1024` | `1..=16384` |
| `auth.password.max_hash_bytes` | `2048` | `64..=16384` |
| `auth.password.max_memory_kib` | `65536` | 每次验证 `8..=262144` KiB |
| `auth.password.max_iterations` | `10` | `1..=64` |
| `auth.password.max_parallelism` | `16` | `1..=32` |

Argon2 还执行两个组合门禁：`max_concurrency * max_memory_kib <= 524288`，并且再乘 `max_iterations` 后不得超过 `4194304` KiB-passes。这样多个单独合法值不能组合成不受控的 process memory 或 CPU work。

JWT 默认关闭。开启时必须同时配置至少一个 issuer、audience 与 key：

| key | default | contract |
|---|---:|---|
| `auth.jwt.issuers` | `[]` | 最多 16 个唯一值，每个最多 512 bytes |
| `auth.jwt.audiences` | `[]` | 最多 16 个唯一值，每个最多 512 bytes |
| `auth.jwt.clock_skew_secs` | `60` | `0..=300` |
| `auth.jwt.reject_expiring_in_less_than_secs` | `0` | `0..=300` |
| `auth.jwt.require_expiration` | `true` | 要求 `exp` claim |
| `auth.jwt.validate_not_before` | `true` | 校验已有 `nbf` claim |
| `auth.jwt.require_not_before` | `false` | 为 `true` 时同时要求开启校验 |
| `auth.jwt.require_type` | `false` | 为 `true` 时要求 header `typ=JWT` |
| `auth.jwt.tenant_claim` | `null` | 可选 identity tenant claim |
| `auth.jwt.metadata_claims` | `[]` | 最多 16 个唯一 name 与 claim mapping |
| `auth.jwt.keys` | `[]` | 最多 32 把 key；多 key 时每把都要唯一 `kid` |

HMAC key 使用标准 Base64，encoded material 最多 8192 bytes，HS256、HS384、HS512 的 decoded key 分别至少为 32、48、64 bytes。RSA、EC 与 EdDSA key 使用最多 65536 bytes 的 PEM。algorithm 与 material format 必须匹配。所有已配置 key 即使 JWT 当前关闭，也会在 plugin startup 解析；错误只返回稳定类别，不输出 secret。

## Password verification 与 lifecycle

`PasswordVerifier::verify` 接收拥有所有权的 `SecretString` 与 PHC hash。只接受 Argon2id v19，解析完整 `Params`，对 memory、iteration 与 parallelism 应用 framework 上限，再由 Argon2 校验 output、salt 和其余 PHC 结构。正确 password 返回 `Ok(true)`，错误 password 返回 `Ok(false)`，畸形或超限 hash 返回 `PasswordVerifyError::HashRejected`。capacity 已满时立即返回 `Busy`，drain 或 shutdown 开始后返回 `Unavailable`。

Argon2 在 `kxed-core` 的 process-scoped bounded blocking worker 上运行。drain 和 shutdown 会关闭新验证，但 Rust 无法抢占已经开始的同步 Argon2。caller 被取消后，plugin task group 仍持有该 work；manager deadline 可以停止等待并报告 lifecycle error，process worker 会继续到受上述 memory 与 work 硬上限约束的计算自行完成。应用不得把这些上限配置成超出自身 shutdown 与资源预算的值。

API 文档：https://docs.rs/kxed-plugin-auth
