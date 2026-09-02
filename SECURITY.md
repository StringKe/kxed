# Security

## 报告漏洞

不要在公开 issue 中披露漏洞、凭据、真实 payload 或可利用细节。使用仓库托管页的 GitHub Private Vulnerability Reporting 创建私密报告，包含受影响版本、最小复现、影响、攻击前提和建议修复。维护者在同一私密线程确认接收、协调修复并发布 security advisory。

GitHub 私密报告流程见 [Privately reporting a security vulnerability](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/privately-reporting-a-security-vulnerability)。

## Framework 安全边界

官方 HTTP Plugin 提供以下当前能力：

- `SecurityPlugin`：body limit、request timeout、CORS、security headers、trusted proxy policy 和有界 rate limit。
- `SessionPlugin`：signed 或 private cookie，以及 memory 或 Redis store。生产 cookie 必须按 TLS 入口配置 `secure`、`http_only` 和合适的 `same_site`。
- `AuthPlugin`：JWT Bearer 验证、bounded Argon2 password service 和 `RequestContext` identity 注入。
- `AuthorizationPlugin`：Casbin cached domain RBAC、deny override 和 default deny。

这些 Plugin 不提供 CSRF token lifecycle、OIDC redirect/callback/PKCE/state/JWKS discovery、TLS termination、secret manager、tenant data isolation 或全局 edge abuse control。Security 的默认 `disabled` 代理策略不读取来源 header，整个进程共用一个 rate key；只有可信入口删除伪造值并写入来源地址后才可启用 `forwarded_headers`，相关 header 合计超过 2048 bytes 时返回 503。业务 TCP、UDP 的加密与对端身份也由业务协议或部署入口负责。应用仍必须完成输入校验、对象级授权、secret rotation、持久数据权限和业务审计。

配置 secret 使用 `SecretString` 等 secrecy wrapper，框架错误、Debug 和运行时日志不得输出 secret、JWT、cookie、业务 payload、body 或 uid 原值。应用日志和自定义 Plugin 必须遵守相同边界。

## Fabric 与部署边界

Fabric TCP 和 chitchat UDP 没有应用层 mTLS 或 gossip HMAC。`7900/tcp` 与 `7901/udp` 只能存在于同一应用的可信私网：

- EC2 使用 Security Group 自引用，只允许 kxed 实例之间访问。
- Kubernetes 使用 NetworkPolicy，只允许同 namespace 和 app label 的 Pod 访问。
- Docker Compose 不把 Fabric 端口发布到 host。
- NGINX、Caddy、Gateway API、Ingress 和公网 LoadBalancer 不发布 Fabric 端口或 `/metrics`。

NGINX、Gateway、Ingress 和 stock Caddy 的 TLS 能力不同。stock Caddy 的 HTTP/WS 示例可自动管理 HTTPS；NGINX 与业务 TCP/UDP 示例默认不增加传输加密。生产必须在 load balancer、reverse proxy 或业务协议中建立所需的机密性与对端认证。

Resident 放置在这条私网信任边界内引入的攻击面与其他 Fabric kind 一致，没有额外弱化：`resident_hosting` 成员事实经 chitchat gossip 传播，与其他成员字段一样没有独立 HMAC；`KIND_RESIDENT_RELEASE`（TCP ask）不携带请求方身份，接收侧只依据自己的所有权视图判定 `Released`/`Retained`/`Absent`/`Busy`。因此任何已进入私网的对端都可以向持有 `TASK_EXECUTION` capability 的 owner 发出伪造的 release 请求，发送方本身不需要任何 capability；接收方只依据自己的放置视图决定：视图仍判定自己是 owner 时回 `Retained`、实体不受影响，否则该实体被 `Relocated` 停用；进程级租约在任何情况下都不受影响；这与已进入私网的攻击者能够伪造其他 task/job 帧属于同一类风险，不是额外的信任降级，其防护同样依赖上述私网隔离措施而非应用层校验。

容器以固定非 root UID/GID 运行，root filesystem 只读，使用 RuntimeDefault seccomp，删除全部 Linux capabilities，禁用 privilege escalation，并且不自动挂载 ServiceAccount token。这些默认值是部署纵深防御，不替代应用级认证和授权。

## 依赖与 advisory 门禁

Auth Plugin 使用 `jsonwebtoken 11.0.0`，关闭 default features，并启用官方 `aws_lc_rs` 与 `use_pem` backend。当前 active dependency graph 不包含 `rsa` package，因此先前 `RUSTSEC-2023-0071` 的 active RSA 路径已经移除。

根 `Cargo.lock` 仍记录 `rkyv 0.7.46`。它来自 SeaORM、sqlx、Rhai 等依赖 manifest 中未启用的 optional dependency metadata；即使没有 active path，`cargo-audit 0.22.2` 仍按 lockfile package 报告 `RUSTSEC-2026-0235`。CI 只对该 ID 使用受控 ignore，并先执行 reachability gate：

```bash
test -z "$(cargo tree --workspace --all-features --target all -i rkyv@0.7.46)"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

这个 ignore 只在第一条命令证明 all-features、all-targets product graph 没有 active path 时有效。解除和阻断条件固定为：

- `rkyv 0.7.46` 或受影响版本进入 active path：立即把 release 标为 `FAIL`，删除 ignore 并升级、替换或关闭引入它的 feature。
- 安全版本替换受影响 package，或 package 从 `Cargo.lock` 消失：删除 ignore，让普通 audit 直接覆盖完整 lockfile。
- advisory 的影响范围或 dependency graph 发生变化：重新证明 reachability，不能沿用旧结果。

当前 active graph 还包含 `Casbin -> Rhai -> smartstring 1.0.1`。`cargo-audit` 将 `RUSTSEC-2026-0249` 报告为 `unmaintained` warning，不是 vulnerability；它不使用 vulnerability ignore。维护者必须跟踪 Casbin/Rhai 的受维护替代或升级，并在 dependency 变化时重新运行 audit。

因此安全状态不能表述为 `no advisory`。交付条件是：除上述 lock-only、不可达的 `RUSTSEC-2026-0235` 外没有 vulnerability，reachability gate 通过，并明确保留 `smartstring` 的 unmaintained warning。

## 发布与响应

使用者应运行最新已修复 release，并在发布前执行 CI、部署 schema、协议 smoke、依赖门禁和适用的 release benchmark。安全修复公告必须写清受影响版本、攻击前提、修复版本、配置或部署缓解措施，以及是否需要 secret rotation 或数据复核。
