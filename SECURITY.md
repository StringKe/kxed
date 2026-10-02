# Security

## 报告漏洞

不要在公开 issue 中披露漏洞、凭据、真实 payload 或可利用细节。使用仓库托管页的 GitHub Private Vulnerability Reporting 创建私密报告，包含受影响版本、最小复现、影响、攻击前提和建议修复。维护者在同一私密线程确认接收、协调修复并发布 security advisory。

GitHub 私密报告流程见 [Privately reporting a security vulnerability](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/privately-reporting-a-security-vulnerability)。

## Framework 安全边界

官方 HTTP Plugin 提供以下当前能力：

- `SecurityPlugin`：body limit、request timeout、CORS、security headers、trusted proxy policy 和有界 rate limit。
- `SessionPlugin`：signed 或 private cookie，以及 memory 或 Redis store。生产 cookie 必须按 TLS 入口配置 `secure`、`http_only` 和合适的 `same_site`。
- `AuthPlugin`：服务端可撤销 token 与 session、可选 JWT 验证、bounded Argon2 password service 和 `RequestContext` identity 注入。
- `AuthorizationPlugin`：按 guard 索引的 domain RBAC、deny override 和 default deny。
- `FlyAccountPlugin`：账户表单的 CSRF、登录、TOTP 和租户流程，复用 AuthPlugin 管理登录态；账户凭据、限流和成员关系由 `AccountService` 提供。

Livecell 协议与 Fly 账户表单各自管理自己的 CSRF；通用 HTTP 路由仍需应用提供 CSRF 保护。这些 Plugin 不提供 OIDC redirect/callback/PKCE/state/JWKS discovery、TLS termination、secret manager、tenant data isolation 或全局 edge abuse control。Security 的默认 `disabled` 代理策略不读取来源 header，整个进程共用一个 rate key；只有可信入口删除伪造值并写入来源地址后才可启用 `forwarded_headers`，相关 header 合计超过 2048 bytes 时返回 503。业务 TCP、UDP 的加密与对端身份也由业务协议或部署入口负责。应用仍必须完成输入校验、对象级授权、secret rotation、持久数据权限和业务审计。

Auth 的 token 只保存 SHA-256 摘要，session cookie 关联独立的服务端认证记录。登出先撤销认证记录，迟到的 cookie session 写回不能恢复身份。JWT 保持无状态，登出不会撤销 JWT。共享 AuthStore 或 SessionStore 撤销、删除或过期后，Panel 和 WebSocket 在下一次检查时拒绝继续操作；已经进入 service 的写入仍须检查当前权限。机制见 [认证合同](docs/AUTH.md)。

Fly 登录和租户切换轮换 session ID，密码与 TOTP 变更要求账户 service 原子更新安全戳，并撤销账户全部 token 与 session。多实例的认证、session、账户与限流数据源由应用选择为共享存储，完整责任见 [Fly 账户合同](docs/FLY.md#账户与会话)。

配置 secret 使用 `SecretString` 等 secrecy wrapper，框架错误、Debug 和运行时日志不得输出 secret、JWT、cookie、业务 payload、body 或 uid 原值。应用日志和自定义 Plugin 必须遵守相同边界。

## Fabric 与部署边界

Fabric TCP 和 chitchat UDP 没有 mTLS，握手完成后的数据帧没有加密也没有完整性保护。可选的 `fabric.psk` 只增加端点准入，不把这两个端口变成公网可暴露的通道。`7900/tcp` 与 `7901/udp` 在任何配置下都只能存在于同一应用的可信私网：

- EC2 使用 Security Group 自引用，只允许 kxed 实例之间访问。
- Kubernetes 使用 NetworkPolicy，只允许同 namespace 和 app label 的 Pod 访问。
- Docker Compose 不把 Fabric 端口发布到 host。
- NGINX、Caddy、Gateway API、Ingress 和公网 LoadBalancer 不发布 Fabric 端口或 `/metrics`。

NGINX、Gateway、Ingress 和 stock Caddy 的 TLS 能力不同。stock Caddy 的 HTTP/WS 示例可自动管理 HTTPS；NGINX 与业务 TCP/UDP 示例默认不增加传输加密。生产必须在 load balancer、reverse proxy 或业务协议中建立所需的机密性与对端认证。

### `fabric.psk` 的安全属性

`fabric.psk`（`KXED__FABRIC__PSK`，至少 8 字符）是可选的、全集群共享的对称预共享密钥，经 `blake3::derive_key` 派生成 32 字节 MAC key，只用于认证，不用于加密。它提供两件事：

- Fabric TCP 握手的双向 MAC 质询。MAC 的输入包含角色 domain 前缀、本条 TCP 连接的两端 socket 地址和两侧的 Hello 与 nonce，因此一侧的 MAC 不能当作另一侧的应答，一条连接上的 MAC 也不能搬到另一条连接上。responder 先验证对端 MAC 再发送自己的，不持密钥的探测方拿不到任何可搬运的 MAC。dial 与 accept 两侧的失败都断开连接并累加 `kxed_fabric_auth_reject_total`。
- gossip 报文与 kv 的 keyed MAC。每个 UDP datagram 带一个绑定带后缀 `cluster_id` 的报文 MAC，验不过的报文在进入 chitchat 前丢弃，不持 PSK 的一方因此既读不到成员 kv，也不能发删除或 reset delta 把真实成员逐出投影。`cluster_id` 追加 PSK 派生后缀，用于识别密钥不一致；此外每个被 Fabric 解析的 kv 都带一个绑定 `cluster_id`、`node_id`、generation、gossip 地址与 key 名的 MAC，验不过按该 kv 缺失处理。因为 `fabric_addr` 缺失会丢弃整条 peer，未认证成员既进不了 membership 投影，也不计入活节点数，无法凭空把集群顶到 32 节点上限。两类失败都计入 `kxed_fabric_gossip_auth_reject_total`：集群名相同、PSK 派生后缀不同或一侧没有后缀的 Syn（PSK 不一致或一侧缺 PSK，由收到 Syn 的一方计数），以及后缀相同但 kv MAC 验不过的成员。

边界必须一并记住：

- 握手后的数据帧明文且无完整性保护，已在链路上的第三方可以读取、修改或丢弃任意帧。
- 连接绑定挡住纯中继，挡不住能逐字节保留 TCP 四元组的透明 MITM，例如同一台机器上的内核转发或被劫持的路由器。
- 连接绑定要求节点间 TCP 路径没有 DNAT/SNAT，`fabric.cluster.advertise` 必须等于对端 socket 实际看到的地址。经过地址转换的路径在 PSK 下全部握手失败，`kxed_fabric_auth_reject_total` 增长，表现与密钥不一致相同；排查时先核对两端 socket 地址，再核对密钥。
- gossip datagram 带 MAC 但没有序号，攻击者可以重放或丢弃合法报文。重放的 delta 只带已被接受过的旧版本，按版本丢弃，不能删除或改写成员状态。
- 密钥是静态对称密钥，没有前向保密。泄露等价于取得整个执行面的成员资格，必须按下面的流程轮换。

因此 PSK 的定位是端点准入与纵深防护，不是通道安全，也不替代 Security Group、NetworkPolicy 或等价的网络隔离。

### PSK 灰度与轮换

进程只接受一个 PSK，没有「同时接受新旧两个密钥」的过渡态。启用、更换或停用 PSK 的三种操作对集群的影响相同：持不同密钥的两组进程互相既建不了 session，也认不了对方的 gossip kv，等价于把集群切成两个互不可见的半区。

按 `fabric.placement.quorum = N/2 + 1` 配置的集群在这个窗口里是 fail-closed 的：两个半区都达不到多数派，`resident_hosts()` 全部 degraded，Resident 与 Cron 一律返回 `Unavailable`，发布 `resident_hosting` 的进程在连续 degraded 30 秒后 `/readyz` 返回 503 并被摘流量。它不会产生双 owner，但有状态实体在窗口内不可用。HTTP、WebSocket、业务 TCP/UDP 与本机 Task 执行不受影响。

因此推荐流程是：

1. 用密码学随机源生成新密钥（例如 `openssl rand -hex 32`），放进 secret manager、Kubernetes Secret 或只有部署账号可读的配置文件；仓库、env 文件与镜像里不出现明文。
2. 选择一个允许有状态实体短暂不可用的窗口，或先把 Resident 与 Cron 负载排空。
3. 整批替换全部进程的密钥并重启，不做半量滚动。滚动更新只保证 quorum 不被破坏，不能让持不同密钥的进程互相可见。
4. 用 `kxed_fabric_live_nodes` 回到预期节点数、`kxed_placement_degraded` 回到 0、`kxed_fabric_auth_reject_total` 与 `kxed_fabric_gossip_auth_reject_total` 停止增长确认收敛。
5. 疑似泄露时按同一流程立即轮换，并复核该密钥有效期内 Fabric 私网的访问记录。

wire 合同变更（frame 结构、wire kind 语义、握手 transcript、gossip 报文 MAC 与 kv 格式）与密钥变更受同一条约束：集群内不能同时运行两种 wire 合同的 binary，必须整批替换。

`deploy/` 的示例只演示密钥的引用方式，不携带密钥：Compose 的 `split` 拓扑由 `prepare-secrets.sh` 生成随机 PSK 并渲染成被 gitignore 的 `secrets/fabric.toml`，通过 compose secret 挂到 image 配置目录的 production overlay `/etc/kxed/environments/production/fabric.toml`，叠加在 image 基础层之上，服务不设置 `KXED_CONFIG_DIR`；Kubernetes 的 `split` overlay 用 `secretKeyRef(kxed-fabric/psk)` 且不加 `optional: true`，Secret 名字写错时 Pod 停在 `CreateContainerConfigError` 而不是静默退回无认证的 mesh；EC2 的 distributed preset 只声明 `KXED_CONFIG_DIR=/etc/kxed/config`，密钥文件由运维投放到 `/etc/kxed/config/environments/production/fabric.toml`。EC2 这条路径是 fail-open 的：文件缺失时进程照常以无认证 mesh 启动。只有部分进程缺文件时，持有 PSK 的 seed 收到缺文件进程的 Syn 会累加 `kxed_fabric_gossip_auth_reject_total` 并触发对应告警；全部进程都缺文件时整个 mesh 以无认证方式互相接纳，没有任何一方拒绝，这个指标不增长，只能由投放流程确认 `fabric.toml` 存在。

Resident 放置在这条私网信任边界内引入的攻击面与其他 Fabric kind 一致，没有额外弱化。`resident_hosting` 成员事实经 chitchat gossip 传播，与其他成员字段共用同一套 kv 认证，未配置 PSK 时没有认证，配置后带 keyed MAC。`KIND_RESIDENT_RELEASE`（TCP ask）不携带请求方身份，接收侧只依据自己的所有权视图判定 `Released`/`Retained`/`Absent`/`Busy`。因此任何已建立 Fabric session 的对端都可以向持有 `TASK_EXECUTION` capability 的 owner 发出伪造的 release 请求，发送方本身不需要任何 capability。建立 session 的门槛取决于是否配置 PSK：未配置时只需要能连上 `7900/tcp`，配置后还需要持有密钥。接收方的处理是固定的：视图仍判定自己是 owner 时回 `Retained` 且实体不受影响，否则该实体被 `Relocated` 停用，进程级租约在任何情况下都不受影响。这与已进入私网的攻击者能够伪造其他 Task 帧属于同一类风险，不是额外的信任降级，防护同样依赖上述网络隔离而不是应用层校验。

容器以固定非 root UID/GID 运行，root filesystem 只读，使用 RuntimeDefault seccomp，删除全部 Linux capabilities，禁用 privilege escalation，并且不自动挂载 ServiceAccount token。这些默认值是部署纵深防御，不替代应用级认证和授权。

## 依赖与 advisory 门禁

Auth Plugin 使用 `jsonwebtoken 11.0.0`，关闭 default features，并启用官方 `aws_lc_rs` 与 `use_pem` backend。当前 active dependency graph 不包含 `rsa` package，因此先前 `RUSTSEC-2023-0071` 的 active RSA 路径已经移除。

根 `Cargo.lock` 仍记录 `rkyv 0.7.46`。它来自 SeaORM、sqlx 等依赖 manifest 中未启用的 optional dependency metadata；即使没有 active path，`cargo-audit 0.22.2` 仍按 lockfile package 报告 `RUSTSEC-2026-0235`。依赖门禁只对该 ID 使用受控 ignore，并先执行 reachability gate：

```bash
tree="$(cargo tree --locked --workspace --all-features --target all -i rkyv@0.7.46)" && test -z "$tree"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

这个 ignore 只在第一条命令退出 0 且输出为空、证明 all-features、all-targets product graph 没有 active path 时有效。解除和阻断条件固定为：

- `rkyv 0.7.46` 或受影响版本进入 active path：立即把 release 标为 `FAIL`，删除 ignore 并升级、替换或关闭引入它的 feature。
- 安全版本替换受影响 package，或 package 从 `Cargo.lock` 消失：删除 ignore，让普通 audit 直接覆盖完整 lockfile。
- advisory 的影响范围或 dependency graph 发生变化：重新证明 reachability，不能沿用旧结果。

因此安全状态不能表述为 `no advisory`。交付条件是：除上述 lock-only、不可达的 `RUSTSEC-2026-0235` 外没有 vulnerability，reachability gate 通过。

## 发布与响应

使用者应运行最新已修复 release，并在发布前执行 `cargo xtask gate`、`cargo xtask release`、部署 schema、协议 smoke、依赖门禁和适用的 release benchmark。安全修复公告必须写清受影响版本、攻击前提、修复版本、配置或部署缓解措施，以及是否需要 secret rotation 或数据复核。
