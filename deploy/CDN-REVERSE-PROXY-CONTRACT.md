# CDN + 反向代理部署契约

本契约面向「浏览器 / 客户端 → CDN（如 CloudFront）→ 源站反向代理（nginx 终止 TLS）→ kxed 应用进程」的部署架构，给出 kxed 对 WebSocket 路径、HTTP 请求头、`trusted_proxy` 配置、运维端口暴露以及上线前自检的精确要求。每一项均以仓库当前源码为准。

## 1. 流量拓扑

```mermaid
flowchart LR
    browser["浏览器 / 客户端"] -- "HTTPS / WSS" --> cdn["CDN 边缘 (CloudFront 等)"]
    cdn -- "HTTPS 回源 (透传公网 Host + X-Origin-Verify)" --> nginx["源站 nginx (终止 TLS)"]
    nginx -- "HTTP/1.1 + Upgrade -> 127.0.0.1:8080" --> app["kxed 业务端口"]
    nginx -- "仅内部 LB 探活 /readyz -> 127.0.0.1:9090" --> mgmt["kxed 运维端口"]
```

## 2. WebSocket 路径与路由契约

kxed 内建插件与应用自定义路由中涉及 WebSocket Upgrade 的路径如下，CDN 与 nginx 必须对这些路径保持 HTTP/1.1 回源并完整透传 `Upgrade` / `Connection` 与 `Origin` 头：

| 路径 | 来源模块 | 默认端口与协议 | 代理与安全要求 |
| --- | --- | --- | --- |
| `/_livecell`（可通过 `LivecellPlugin::with_endpoint` 修改） | `crates/plugins/src/livecell/builder.rs` | 业务 HTTP 端口；同时承载 `GET`（能力探测 / WS Upgrade）、`QUERY`、`POST`（HTTP 回退） | 必须透传 `Upgrade`、`Connection`、`Host`、`Origin`、`Sec-Fetch-Site`；同端点下的 `/_livecell/upload`、`/upload/direct`、`/direct/complete`、`/locale`、`/assets/<hash>/<path>` 同步走业务端口 |
| `/_mesh/v1`（常量 `DEFAULT_MESH_PATH`，可通过 `mesh.path` 修改） | `crates/plugins/src/mesh/config.rs` | 业务 HTTP 端口；子协议 `kxed-mesh-v1`；非 WS GET 返回 `426 Upgrade Required` | 服务端对等长连接，无浏览器 `Origin`。与 `SecurityPlugin` 同进程启用时自动纳入 `WebsocketOrigin` 精确路径豁免（拒绝 `..`、`%5f`、尾斜杠、前缀混淆）。若不跨公网组网，应在 nginx 层阻断或限制来源 IP |
| 应用自定义 WS 路由 | `App::ws_route` / Procedure WS 路由 | 默认与 HTTP 共享 `server.http.bind`；配置 `server.websocket.bind` 时由独立端口承载 | 运行 `<app> routes` 查看应用注册的全部 `ws` 路由与监听端口 |

## 3. 请求头精确要求

### 3.1 `Host` 与回源 SNI

- **源码现状**：
  - 无状态 CSRF 守卫（`crates/core/src/request/csrf.rs`：`is_same_origin_with_scheme`）与 WebSocket 同源守卫（`crates/plugins/src/security/guards/origin.rs`：`WebsocketOrigin`）做同源比对时，默认**仅读取单个规范化 `Host` 头（或 HTTP/2 `:authority`）**；仅当显式开启 `security.trusted_proxy.trust_forwarded_host = true`（且经可信代理判定通过）时，才会采信经规范化校验的 `X-Forwarded-Host` 作为权威对外主机（详见 3.4 节）。
  - HTTP 缓存与 Livecell 响应缓存（`crates/plugins/src/cache/http/policy/mod.rs`、`crates/plugins/src/livecell/http/cache.rs`）同样**仅读 `Host`，严禁读取 `X-Forwarded-Host`** 以防缓存投毒。
- **强制要求**：
  - CDN 回源必须转发客户端原始公网 `Host` 头，源站 nginx 必须通过 `proxy_set_header Host $host;` 原样传给 kxed。
  - 若 CDN 把 `Host` 改写为回源域名（例如 `origin.example.com`），浏览器携带的 `Origin: https://app.example.com` 将与 `Host` 不一致，导致 `WebsocketOrigin` 与 `Csrf` 返回 `403 Forbidden`（除非将该公网 Origin 显式加入 `security.cors.allow_origins`）。
  - **CloudFront SNI 陷阱**：若在 CloudFront 使用 Edge Function 动态改写回源 SNI，WebSocket Upgrade 请求可能不执行该改写并触发源站 TLS 握手失败（返回 `502`）。源站 nginx 应直接配置覆盖公网域名的证书（如通配证书），让 CDN 转发公网 `Host` 并直接以该域名做 TLS SNI 握手，不要依赖 Function 改写 SNI。
  - 建议配置 `security.trusted_hosts` 锁定允许的公网域名列表；开启 `security.https_redirect.enabled = true` 时 `trusted_hosts` 为必填项（见 `crates/plugins/src/security/config/mod.rs`）。

### 3.2 `Origin` 与 `Sec-Fetch-Site`

- **WebSocket 握手**：`SecurityPlugin` 默认启用 `security.cors.enforce_websocket_origin = true`（`crates/plugins/src/security/guards/origin.rs`）。浏览器 WS 握手必须携带**单个** `Origin` 头，缺失或重复一律 `403`；当边缘协议为 `https` 时拒绝 `http://` 降级 Origin。
- **非安全 HTTP 方法**：`security.csrf.enabled = true`（`crates/plugins/src/security/guards/csrf.rs`）对非 `GET/HEAD/OPTIONS/TRACE` 请求校验单个 `Sec-Fetch-Site` 或单个 `Origin`。
- **代理要求**：CDN 缓存/源请求策略与 nginx 必须原样透传 `Origin` 与 `Sec-Fetch-Site`，不得剥离、改写或重复追加。

### 3.3 `X-Forwarded-Proto`

- `crates/plugins/src/security/guards/forwarded.rs` 读取首个非空 `X-Forwarded-Proto` 值；仅在 `security.trusted_proxy.policy = "forwarded_headers"` 且连接对端 IP 命中 `security.trusted_proxy.cidrs`（或 `cidrs` 为空）时采信（见 `crates/plugins/src/security/guards/client_ip.rs`）。
- 该值决定权威 `RequestScheme`，直接影响 HSTS 注入、`https_redirect`、`Origin` 防 `http://` 降级以及 `RequestOrigin` 推导。
- 在 `CDN(HTTPS) → nginx(HTTPS) → kxed(HTTP)` 链路下，nginx 应确保向 kxed 写入准确的 `X-Forwarded-Proto`（若外层 CDN 经 HTTP 回源，应优先映射 `CloudFront-Forwarded-Proto` 或固定由 TLS 终止层写入 `https`）。

### 3.4 `X-Forwarded-Host`

- **默认关闭（严格 fail-closed）**：`security.trusted_proxy.trust_forwarded_host` 默认为 `false`，此时 kxed **不读取也不采信 `X-Forwarded-Host`**。常规部署仍应保持 `Host` 本身为公网域名，切勿无故依赖改写后的 `Host` + `X-Forwarded-Host`。
- **可选开启**：当上游 CDN/反代无法原样透传公网 `Host`、只能以 `X-Forwarded-Host` 传入对外主机时，可显式开启 `security.trusted_proxy.trust_forwarded_host = true`（仅允许在 `security.trusted_proxy.policy = "forwarded_headers"` 下配置，见 `crates/plugins/src/security/config/trusted_proxy.rs`）。
  - 仅在请求来自可信代理（连接对端命中 `trusted_proxy.cidrs` 且满足已配置的 `origin_secret`/`origin_secrets` 校验）时采信，统一贯通 `RequestOrigin`、CSRF、WebSocket 同源与 `https_redirect`。
  - 对重复值、空白或畸形 `X-Forwarded-Host` 严格 fail-closed，返回 `400 Bad Request`（`http_invalid_host`）。
  - 仍建议同时配置 `security.trusted_hosts` 锁定允许的公网域名白名单；HTTP 响应缓存键仍仅读 `Host`。

### 3.5 `X-Forwarded-For` 与自定义客户端 IP 头

- 在 `security.trusted_proxy.policy = "forwarded_headers"` 下：
  1. 若配置了 `security.trusted_proxy.client_ip_header`（如 `CF-Connecting-IP`），对端可信时优先读取该头中的单个合法 IP；头缺失时回退 `X-Forwarded-For`（从右向左跳过 `trusted_proxy.cidrs`）。
  2. 未配置 `client_ip_header` 时按标准 `X-Forwarded-For` / `X-Real-IP` / `Forwarded` 还原。
  3. 若 `policy` 为 `unset`/`peer` 或直连对端不在 `cidrs` 内，kxed 会忽略转发头，递增 `kxed_security_forwarded_header_ignore_total` 指标并每 60s 限频打印告警。

### 3.6 回源校验头（`X-Origin-Verify`）

- 防止客户端绕过 CDN 直连源站 IP，可在 nginx 侧校验自定义共享密钥头，也可在 kxed 侧同步配置 `security.trusted_proxy.origin_secret_header` 与 `security.trusted_proxy.origin_secret` / `security.trusted_proxy.origin_secrets`（须成对配置，每个密钥 16–1024 字节且不含控制字符或空白，常量时间比对，缺失或不匹配返回 `403` `http_origin_verification_failed`，放行前自动剥离该敏感头，见 `crates/plugins/src/security/guards/origin_secret.rs`）。
- **零停机轮换**：`origin_secrets` 支持多值密钥列表（最多 16 项），可单独配置也可与 `origin_secret` 并存（运行时合并去重校验）。轮换时先将新旧两把密钥同时放入 `origin_secrets` 并滚动上线，再切换 CDN 回源头为新密钥，最后移除旧密钥，全程零停机。

## 4. `trusted_proxy` 与连接上限配置指南

源站 nginx 与 kxed 同机部署（`127.0.0.1` 回环转发）时的推荐配置：

```toml
[security]
trusted_hosts = ["app.example.com"]

[security.trusted_proxy]
policy = "forwarded_headers"
# 同机 nginx 仅信任回环地址；若跨机代理，填代理内网 IP/CIDR（最多 64 项）
cidrs = ["127.0.0.1/32", "::1/128"]
# 可选：若 CDN 注入单值真实 IP 头（且由 nginx 透传），在此指定
# client_ip_header = "CF-Connecting-IP"
# 可选：若上游无法透传公网 Host 而仅传 X-Forwarded-Host，可显式开启（默认 false，严格 fail-closed）
# trust_forwarded_host = false
# 可选：若需在应用层双保险校验回源密钥（须与 origin_secret_header 成对设置，每项 >= 16 字节）
# origin_secret_header = "X-Origin-Verify"
# origin_secret = "<经环境变量 KXED__SECURITY__TRUSTED_PROXY__ORIGIN_SECRET 注入>"
# 或使用多值列表支持零停机双密钥轮换（最多 16 项，可与 origin_secret 并存合并去重）
# origin_secrets = ["<旧密钥>", "<新密钥>"]
```

补充约束：

- **单客户端并发连接上限**：业务端口默认豁免 `127.0.0.0/8`（`server.connections.exempt_sources`），同机 nginx 转发时单客户端并发上限须由 nginx 的 `limit_conn` 执行；跨机 nginx 须将代理网段加入 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`。
- **请求体上限对齐**：`security.max_body_bytes` 默认 `2 MiB`（`2097152`），nginx 的 `client_max_body_size` 须同步匹配（使用 Livecell 文件上传时两端同步调大）。

## 5. 健康检查、指标与管理端口

| 端点 | 监听端口 | 暴露策略 | 说明 |
| --- | --- | --- | --- |
| `/readyz` | `server.management.bind`（推荐 `127.0.0.1:9090`） | 仅对内网或上游 LB 暴露，可选由 nginx 按精确路径转发 | 就绪探针；停机排空或插件未就绪时返回 `503` |
| `/healthz` | `server.management.bind` | **严禁暴露公网**；仅本机 systemd / 内网探活 | 进程存活探针 |
| `/metrics` | `server.management.bind` | **严禁暴露公网**；仅内网 Prometheus 抓取 | Prometheus 指标快照 |
| `/stat` | `server.management.bind` | **严禁暴露公网**；仅本机或内网运维 | 节点运行态快照 |
| 业务管理后台（如 Fly `/admin`） | `server.http.bind`（默认 `127.0.0.1:8080`） | 经 CDN + nginx 公网可达，受认证与 CSRF/Origin 守卫保护 | 依赖 `Host`/`Origin`/`X-Forwarded-Proto` 正确透传 |

配置了 `server.management.bind` 时，业务端口对 `/healthz`、`/readyz`、`/metrics`、`/stat` 一律返回 `404`；公开监听非回环地址时必须显式设置 `server.management.bind`、`KXED_ENV` 与 `security.trusted_proxy.policy`，否则进程拒绝启动（详见 [`deploy/README.md`](README.md#运维端口)）。

## 6. 参考 nginx 片段（CDN + TLS 终止）

以下片段可直接作为 `http {}` 内单个 kxed 应用的 vhost 模板（按实际域名、证书路径、端口与密钥替换占位符）：

```nginx
# 放在 http {} 顶层（每个 nginx 实例定义一次）
map $http_upgrade $connection_upgrade {
    default upgrade;
    '' '';
}

# 若 CDN 经 HTTP 回源，可优先使用 CloudFront-Forwarded-Proto；HTTPS 回源时 $scheme 即为 https
map $http_cloudfront_forwarded_proto $kxed_forwarded_proto {
    default $http_cloudfront_forwarded_proto;
    '' $scheme;
}

limit_conn_zone $binary_remote_addr zone=kxed_client:10m;
limit_conn_status 429;

upstream kxed_app_http {
    server 127.0.0.1:8080;
    keepalive 64;
    # 短于 kxed 默认 30s 读头超时，避免复用已被应用关闭的空闲连接导致非幂等请求回 502
    keepalive_timeout 20s;
}

upstream kxed_app_mgmt {
    # 重启窗口内避免 nginx 将唯一回环节点判死导致 /readyz 持续 502
    server 127.0.0.1:9090 max_fails=0;
}

server {
    listen 443 ssl http2;
    listen [::]:443 ssl http2;
    server_name app.example.com;

    ssl_certificate /etc/nginx/certs/app.example.com/fullchain.pem;
    ssl_certificate_key /etc/nginx/certs/app.example.com/privkey.pem;

    # 校验 CDN 回源密钥，阻断绕过 CDN 的直连流量（替换为实际密钥）
    if ($http_x_origin_verify != "CHANGE_ME_ORIGIN_VERIFY_SECRET") {
        return 403;
    }

    # 与 security.max_body_bytes 对齐（使用 Livecell 上传时同步调大）
    client_max_body_size 2m;

    # 运维敏感端点严禁经公网访问
    location ~ ^/(healthz|metrics|stat)$ {
        return 404;
    }

    # 若不对外开放跨机房 Mesh，可按需在公网入口阻断 /_mesh/v1
    # location = /_mesh/v1 {
    #     return 404;
    # }

    # 可选：供上游 LB 探测就绪状态
    location = /readyz {
        access_log off;
        proxy_pass http://kxed_app_mgmt;
        proxy_http_version 1.1;
    }

    location / {
        limit_conn kxed_client 256;
        proxy_pass http://kxed_app_http;
        proxy_http_version 1.1;

        # 保持公网 Host 与客户端 Origin 一致（csrf.rs / origin.rs 仅读 Host）
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $kxed_forwarded_proto;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;

        # WebSocket Upgrade（/_livecell 等）必填；普通请求自动保持 HTTP/1.1 keepalive
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;

        # 流式与长连接配置
        proxy_request_buffering off;
        proxy_max_temp_file_size 0;
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
    }
}
```

## 7. 上线前与发布后自检闭环

1. **静态配置预检**：

   ```bash
   <app> config check
   ```

2. **MySQL / TiDB 会话语句白名单预检**（在发布前确认目标库不会拒绝 kxed 的会话 `SET` 语句，如 TiDB Cloud Essential）：

   ```bash
   # 查看全部白名单语句
   <app> db session check --list
   # 对目标库逐条试跑
   <app> db session check
   ```

3. **公网入口自检**（验证 HTTP 可达性、WebSocket 101 升级、`Origin`/`Host` 一致性与代理头透传，失败时自动归因 CDN 边缘层 / 反向代理层 / 应用层并给出修法）：

   ```bash
   <app> doctor --url https://app.example.com
   # 指定自定义 WS 路径或 JSON 输出
   <app> doctor --url https://app.example.com --ws-path /_livecell --json
   ```
