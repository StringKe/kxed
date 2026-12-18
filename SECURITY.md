# 安全与漏洞报告

## 报告漏洞

通过仓库的 [Private Vulnerability Reporting](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/privately-reporting-a-security-vulnerability) 提交私密报告。附上版本或提交哈希、最小复现、触发条件和影响。请删除真实凭据，不要在公开 Issue 或 PR 披露漏洞。

## 支持版本

安全修复只发布到最新的 `0.0.x-alpha` 系列（当前为 `0.0.19-alpha`）。旧版请升级，项目不回移补丁。

## 框架与应用的职责

| 要保护的对象 | 接入点 | 应用要做的事 |
| --- | --- | --- |
| HTTP 与 WebSocket | [SecurityPlugin](crates/plugins/docs/SECURITY.md) | 设置可信代理、域名、来源和配额 |
| 浏览器会话 | [SessionPlugin](crates/plugins/docs/SESSION.md) | 选择存储，配置 Cookie 保护，验证表单令牌 |
| 身份 | [AuthPlugin](crates/plugins/docs/AUTH.md) | 配置认证方式，处理吊销与重新认证 |
| 第三方登录与令牌签发 | [外部登录](crates/plugins/docs/OAUTH.md) · [授权服务器](crates/plugins/docs/OAUTH-PROVIDER.md) | 区分客户端与签发方。核对回调地址、会话、客户端类型、授权范围和撤销路径 |
| 页面诊断 | [调试条](crates/plugins/docs/DEBUG-BAR.md) · [请求记录](crates/plugins/docs/INSPECT.md) | 控制谁可读取记录和保留多久，限制记录内容，隔离管理端口 |
| 宿主和跨端更新 | [客户端核心](clients/core/README.md) · [资源分发](crates/plugins/docs/DELIVERY.md) | 校验窗口来源、清单、资源签名及摘要，验证吊销和回退 |
| 操作与记录 | [Cedar 授权](crates/plugins/docs/AUTHZ.md) | 声明策略，检查具体记录，限制查询范围 |

### 公开 Procedure 路径与多路传输门禁

`public` 只开放声明的方法与路径。MCP、gRPC 与 WebSocket 可以复用连接，每次调用仍需检查权限。携带 Cookie 的写请求还要检查来源。

调用 `POST /_rpc/{name}` 或 `POST /mcp` 时发送 `application/json`。媒体类型不符返回 415，跨站请求被拒返回 403。详见 [Procedure](docs/reference/PROCEDURE.md)。

### HTTP 与 WebSocket 默认防线

| 注册 `SecurityPlugin` 后 | 默认值 | 检查项 |
| --- | --- | --- |
| Host 白名单、HTTPS 跳转 | 关 | 启用跳转后，明文 GET 和 HEAD 返回 308，明文写请求返回 400 |
| WebSocket Origin、无状态 CSRF | 开 | 非浏览器握手也要带允许的 Origin。GET 和 HEAD 不应写数据 |
| 请求限流 | 开 | 多实例使用共享后端，检查 Redis 不可用时的 503 |
| 默认 CSP | 严格 | 响应未指定 CSP 时补齐。Livecell 页面单独设置 |

### 可信代理与客户端 IP 还原

直连选 `peer`。网关后选 `forwarded_headers`，只信任代理所在网段。让网关覆盖客户端传入的转发头，并透传正确的 Host 和协议。用[来源与限流规则](crates/plugins/docs/SECURITY.md#来源-key-与限流)核对实际采用的客户端地址。

### 公网暴露检查与运维端口隔离

业务端口监听非回环地址前检查以下四项。

1. 注册 `SecurityPlugin`。仅当无 Cookie 且网关承担全部防护时，才考虑 `server.http.allow_without_security`。仓库示例网关没有 CSRF 和 Origin 检查。
2. 注册安全插件后显式设置 `security.trusted_proxy.policy`。
3. 为 `server.management.bind` 选择独立内网地址。[运维端口](deploy/README.md#运维端口)的健康检查、指标和请求详情不要求登录，不能向公网开放。
4. 生产环境显式设置 `KXED_ENV=production`。选用默认环境并隐式加载了它的覆盖层时，非回环公开监听会被拒绝。启用公开连接的 release 构建在回环地址上也有这项检查。

[独立 HTTP 监听](docs/reference/HTTP.md#独立-http-监听)需要单独核对绑定地址、应用授权和请求预算。内部接口只绑定使用它的网络。管理网络中的 `/drain/tasks` 可以改变任务领取状态，禁止通过业务代理转发。

### 调试数据与查看者隔离

启用 [DebugBarPlugin](crates/plugins/docs/DEBUG-BAR.md) 后，检查未授权用户无法打开查询端点，两名有权用户互相查不到对方的记录。自定义检查应返回能区分查看者的标识。匿名开发模式使用共享身份，仅用于隔离的本地环境。

插件不要把原始凭据、请求正文或敏感值拼进事件摘要和日志消息。调试字段的脱敏规则不能代替源头筛选。详见[会话与采集边界](docs/design/KXED-DEBUG.md)。

### 应用密钥

- 每个环境独立设置 `app.key`。计划轮换时用 `app.previous_keys` 过渡。旧密钥泄露时换新、移除泄露的密钥并重启。参见[密钥派生](crates/core/src/crypto/README.md#密钥派生)。
- 签名令牌的内容可读，敏感载荷用 `encrypt_json`。签名 URL 不绑定域名，邀请链接应设有效期。
- [加密配置](docs/reference/CONFIGURATION.md#加密配置文件)单独使用 `KXED_CREDENTIALS_KEY`。限制能读取配置或[执行运维命令](deploy/README.md#执行运维命令)的账户，`credentials show` 会输出明文。

### 入站 webhook 与出站 HTTP

用 `VerifiedWebhook<S>` 验签，按[业务事件 ID 去重](docs/how-to/COOKBOOK.md#webhook-按业务-id-去重)。数据库写入也要幂等。访问用户提供的 URL 时用 `ctx.http()?.only_public_targets()`，详见[重定向与 SSRF](crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)。

### 对象级授权与租户作用域

单条操作对目标记录调用 `ctx.auth().authorize(action, &record)`。列表先限定租户，应用 `plan_filter` 生成的条件，再计数和分页。后台任务和订阅也要检查主体能否访问对应资源。

### Fly 账户

核对[后台登录流程](crates/livecell/docs/FLY.md)的登录限流、TOTP、恢复码与会话吊销。登录和切换租户后验证会话 ID 已轮换。改密或重置 TOTP 后，检查旧会话不能继续操作。

### 多站点授权与凭据撤销

子站接收角色与策略后，用允许和拒绝两种身份访问同一资源，再撤销其中一方的授权并重新发起请求。查看同步状态和服务端拒绝结果。菜单是否隐藏不能证明接口已限制访问。见[清单同步](crates/plugins/docs/AUTH-SYNC.md)。

本地验签只能按密钥和令牌声明判断有效性。需要即刻知道令牌是否已撤销时，按[授权服务设计](docs/concepts/OAUTH-PROVIDER.md)选择能检查服务端状态的路径，并明确缓存期限。

## Fabric 与部署边界

Fabric 默认使用 `7900/tcp` 和 `7901/udp`。只允许集群节点互访，限制握手流量。部署方式见[环境选择](deploy/README.md)。

### `fabric.psk` 的安全属性

监听或广播地址离开回环时，配置至少 32 字节随机密钥。同组节点共享密钥，节点泄露时整个集群都要轮换。

1. 保持旧 `fabric.psk`，将新密钥写入只接收的 `fabric.psk_accept`。
2. 所有节点更新后，改用新密钥发送，保留旧密钥接收。
3. 确认全组已切换，再移除旧密钥。详见 [Fabric 传输](crates/runtime/docs/FABRIC-TRANSPORT.md#fabricpsk-提供什么)。

## 依赖与 advisory 门禁

运行 `cargo xtask gate --only advisory` 检查工作区、fuzz 和第三方依赖。漏洞、unsound 与 yanked 公告让检查失败；unmaintained 公告只打印，因为上游没有替代版本时只能加 ignore，而 ignore 会把同一个包日后的漏洞一起放过。审计不带任何 ignore。解码器测试见 [fuzz](fuzz/README.md)。

| 使用位置 | 核对内容 |
| --- | --- |
| 账户与应用数据 | Argon2id 密码哈希、BLAKE3 子密钥、AES-256-GCM 加密 |
| Fabric | Noise 握手和 AES-256-GCM，另核对节点隔离和组密钥 |
| TLS | 按启用的 feature 核对 aws-lc-rs 或 ring，检查实际协商结果 |
| 可选算法 | [kxed-utils](crates/utils/README.md) 的 ML-KEM、ML-DSA 与 RSA 功能按需启用 |

## 发布与响应

维护者在原私密线程跟进，按[发布流程](docs/maintainers/RELEASING.md)发布修复版。安全公告列明受影响的版本、触发条件和处置步骤。

应用方检查 `Cargo.lock` 中的 `kxed` 与子包版本，更新依赖约束并运行 `cargo update -p kxed`。按公告轮换密钥或清理会话，再运行 `cargo audit` 核对依赖。
