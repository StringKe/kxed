# 在 CDN 和反向代理后部署 kxed

浏览器访问的是公网域名。CDN 回源时保留该域名和协议，nginx 把业务请求转到 `8080`。管理端口 `9090` 只允许内网访问。

[WebSocket 路径](#2-websocket-路径与路由契约) · [请求头](#3-请求头精确要求) · [nginx 示例](#6-参考-nginx-片段cdn--tls-终止) · [发布检查](#7-上线前与发布后检查)

## 1. 流量拓扑

```mermaid
flowchart LR
    browser["浏览器 / 客户端"] -- "HTTPS / WSS" --> cdn["CDN 边缘 (CloudFront 等)"]
    cdn -- "HTTPS 回源 (透传公网 Host + X-Origin-Verify)" --> nginx["源站 nginx (终止 TLS)"]
    nginx -- "HTTP/1.1 + Upgrade -> 127.0.0.1:8080" --> app["kxed 业务端口"]
    nginx -- "仅内部 LB 探活 /readyz -> 127.0.0.1:9090" --> mgmt["kxed 运维端口"]
```

## 2. WebSocket 路径与路由契约

用 `./app routes` 核对实际路径。对于 WebSocket，CDN 和 nginx 以 HTTP/1.1 回源并透传 `Upgrade`、`Connection` 和 `Origin`。

| 路径 | 来源模块 | 默认端口与协议 | 代理与安全要求 |
| --- | --- | --- | --- |
| `/_livecell`（可通过 `LivecellPlugin::with_endpoint` 修改） | `crates/plugins/src/livecell/builder.rs` | 业务 HTTP 端口；同时承载 `GET`（能力探测 / WS Upgrade）、`QUERY`、`POST`（HTTP 回退） | 必须透传 `Upgrade`、`Connection`、`Host`、`Origin`、`Sec-Fetch-Site`；同端点下的 `/_livecell/stream`、`/_livecell/stream/rebind`、`/_livecell/runtime.js`、`/_livecell/style.css`、`/_livecell/upload`、`/_livecell/upload/import`、`/_livecell/upload/direct`、`/_livecell/upload/direct/complete`、`/_livecell/locale`、`/_livecell/assets/<hash>/<path>` 也走业务端口 |
| `/_mesh/v1`（常量 `DEFAULT_MESH_PATH`，可通过 `mesh.path` 修改） | `crates/plugins/src/mesh/config/mod.rs` | 独立私网监听端口 `mesh.bind`（非业务 HTTP 端口）；子协议 `kxed-mesh-v1`，协议版本 `2`；路径错回 `404`，非 WS GET 回 `426` | 服务端私网直连长连接（VPC / WireGuard / Tailscale），不经 CDN、nginx 或 `SecurityPlugin`，不挂载到公网入口；L4 按内核 `peer_addr` 校验 `mesh.allow_ips` 与 `mesh.max_connections`，支持原生 `mesh.tls.enabled` 与应用层 `mesh.e2e_mode` |
| 应用自定义 WS 路由 | `App::ws` / Procedure WS 路由 | 默认与 HTTP 共享 `server.http.bind`；配置 `server.websocket.bind` 时由独立端口承载 | 运行 `<app> routes` 查看应用注册的全部 `ws` 路由与监听端口 |

## 3. 请求头精确要求

### 3.1 `Host` 与回源 SNI

1. 让 CDN 保留公网 `Host`。nginx 向应用传递相同的主机和端口。CSRF 与 WebSocket 默认比较单个 `Host`（HTTP/2 为 `:authority`）和浏览器 `Origin`。
2. 源站证书覆盖回源 SNI 使用的域名。若只在 WebSocket 握手时报 502，核对 CloudFront 发给源站的 SNI 和证书。不要依赖边缘函数为 Upgrade 请求改写 SNI。
3. 配置 `security.trusted_hosts` 限定允许的公网域名。开启 `security.https_redirect.enabled` 时必填。

`Host` 被改写成 `origin.example.com`，而 `Origin` 仍为 `https://app.example.com` 时，同源检查可能返回 403。HTTP 与 Livecell 响应缓存始终只读 `Host`。

### 3.2 `Origin` 与 `Sec-Fetch-Site`

- **WebSocket 握手**：`SecurityPlugin` 默认启用 `security.cors.enforce_websocket_origin = true`（`crates/plugins/src/security/guards/origin.rs`）。浏览器 WS 握手必须携带**单个** `Origin` 头，缺失或重复一律 `403`；当边缘协议为 `https` 时拒绝 `http://` 降级 Origin。
- **非安全 HTTP 方法**：`security.csrf.enabled = true`（`crates/plugins/src/security/guards/csrf.rs`）对非 `GET/HEAD/OPTIONS/TRACE` 请求校验单个 `Sec-Fetch-Site` 或单个 `Origin`。
- **代理要求**：CDN 缓存/源请求策略与 nginx 必须原样透传 `Origin` 与 `Sec-Fetch-Site`，不得剥离、改写或重复追加。

### 3.3 `X-Forwarded-Proto`

应用只信任 `forwarded_headers` 策略下的可信代理，读取首个非空 `X-Forwarded-Proto`。该值决定 `RequestScheme`、HSTS、HTTPS 重定向和 Origin 降级检查。

CDN 和源站都用 HTTPS 时，由 nginx 写入 `$scheme`。如果回源使用 HTTP，必须由可信入口覆盖客户端伪造的协议头，向应用传递原始浏览器协议。

### 3.4 `X-Forwarded-Host`

默认忽略该头。只有无法透传公网 `Host` 时，才设置 `security.trusted_proxy.trust_forwarded_host = true`，并同时满足以下要求。

- 使用 `forwarded_headers`，连接对端命中 `trusted_proxy.cidrs`。若启用回源密钥，先通过密钥校验。
- 入口覆盖客户端自带的 `X-Forwarded-Host`。仅发送一个规范主机名。重复、空白或畸形值返回 400 `http_invalid_host`。
- 核对 `security.trusted_hosts`。应用用该头计算 `RequestOrigin`、CSRF、WebSocket 同源和 HTTPS 重定向，缓存仍按 `Host` 分区。

### 3.5 `X-Forwarded-For` 与自定义客户端 IP 头

使用 `security.trusted_proxy.policy = "forwarded_headers"` 时，先核对对端地址是否属于 `trusted_proxy.cidrs`。

| 来源与配置 | 客户端地址的判定 |
| --- | --- |
| 可信代理，已设 `client_ip_header` | 自定义头须提供一个合法地址。缺失、格式错误或多值时返回 503，即使有 `X-Forwarded-For` 也一样 |
| 回环直连且完全没有转发头 | 使用回环对端地址 |
| 可信代理，未设 `client_ip_header` | 按 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded` 还原地址。解析转发链时从右向左跳过可信代理 |
| 非可信对端，或策略为 `unset`、`peer` | 忽略转发头，计入 `kxed_security_forwarded_header_ignore_total`。告警每 60 秒最多一次 |

### 3.6 回源校验头（`X-Origin-Verify`）

CDN 必须覆盖客户端自带的回源头。可以在 nginx 校验，也可让应用校验。若两层都校验，密钥须一致。

| 配置 | 约束 |
| --- | --- |
| `security.trusted_proxy.origin_secret_header` | 与 `origin_secret` 或 `origin_secrets` 成对设置 |
| `origin_secret` | 每项 16 到 1024 字节，不含空白或控制字符 |
| `origin_secrets` | 最多 16 项，可与单值合并去重 |

应用以常量时间比较密钥。缺失或不匹配返回 403 `http_origin_verification_failed`，通过后移除该头。轮换时先让所有校验层接受新旧两把密钥，再改 CDN，确认请求通过后移除旧密钥。

## 4. `trusted_proxy` 与连接上限配置指南

以下配置写在 `config/security.toml`。它假设 nginx 和应用同机运行，CDN 在上游覆盖客户端传入的地址与回源头。

```toml
# config/security.toml
trusted_hosts = ["app.example.com"]

[trusted_proxy]
policy = "forwarded_headers"
# 同机 nginx 仅信任回环地址；若跨机代理，填代理内网 IP/CIDR（最多 1024 项）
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

### 连接与上传限制

- **单客户端并发连接上限**：业务端口默认豁免 `127.0.0.0/8`（`server.connections.exempt_sources`），同机 nginx 转发时单客户端并发上限须由 nginx 的 `limit_conn` 执行；跨机 nginx 须将代理网段加入 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`。
- 上传返回 413 时，先查 nginx 的 `client_max_body_size`，再查[实际监听端口](../docs/reference/HTTP.md#独立-http-监听)的请求体上限和启用的 `security.max_body_bytes`。使用 Livecell 上传时，还要单独核对 `LivecellLimits::max_upload_bytes` 对文件大小的限制。

## 5. 健康检查、指标与管理端口

| 端点 | 监听端口 | 暴露策略 | 说明 |
| --- | --- | --- | --- |
| `/readyz` | `server.management.bind`（推荐 `127.0.0.1:9090`） | 仅对内网或上游 LB 暴露，可选由 nginx 按精确路径转发 | 就绪探针；停机排空或插件未就绪时返回 `503` |
| `/healthz` | `server.management.bind` | **严禁暴露公网**；仅本机 systemd / 内网探活 | 进程存活探针 |
| `/metrics` | `server.management.bind` | **严禁暴露公网**；仅内网 Prometheus 抓取 | Prometheus 指标快照 |
| `/stat` | `server.management.bind` | **严禁暴露公网**；仅本机或内网运维 | 节点运行态快照 |
| 业务管理后台（如 Fly `/admin`） | `server.http.bind`（默认 `127.0.0.1:8080`） | 经 CDN + nginx 公网可达，受认证与 CSRF/Origin 守卫保护 | 依赖 `Host`/`Origin`/`X-Forwarded-Proto` 正确透传 |

配置了 `server.management.bind` 时，业务端口对 `/healthz`、`/readyz`、`/metrics`、`/stat` 一律返回 `404`；公开监听非回环地址时必须显式设置 `server.management.bind`、`KXED_ENV` 与 `security.trusted_proxy.policy`，否则进程拒绝启动（详见 [`deploy/README.md`](README.md#运维端口)）。

### 管理接口与独立监听

代理只按需要转发就绪路径。`/drain/tasks` 支持改变进程的领取状态，必须留在管理网络。禁止将整个管理端口配置为业务请求失败后的备用上游。内部 JSON-RPC 属于独立业务监听，同样需要单独规划谁可以访问。

上线时从入口地址、后端业务端口和管理地址分别检查。入口应拒绝读取内部指标和排空状态，后台节点可在管理地址读取探针。即使外层把未知路径改写为 HTML，也要核对响应类型和内容，避免把 SPA 首页误判为探针成功。

## 6. 参考 nginx 片段（CDN + TLS 终止）

将以下片段放入 `http {}`。替换域名、证书和回源密钥占位符。示例假设浏览器只用 HTTPS，CDN 用 HTTPS 回源，且源站限制为受信任的 CDN 与负载均衡器。

`limit_conn` 使用 nginx 看到的地址。若连接对端是 CDN，应先在入口按可信 CDN 网段恢复客户端地址并同步核对转发头。否则多个用户会共享同一额度。

```nginx
# 放在 http {} 顶层（每个 nginx 实例定义一次）
map $http_upgrade $connection_upgrade {
    default upgrade;
    '' '';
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

    # Mesh 使用独立私网监听端口 mesh.bind，不挂载在业务 HTTP 端口，不应经公网反代转发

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

        # 保留公网主机与端口。$remote_addr 须已按可信 CDN 来源还原。
        proxy_set_header Host $http_host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $remote_addr;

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

## 7. 上线前与发布后检查

在与服务相同的工作目录和环境下执行。用实际二进制名替换 `./app`。

```bash
./app config check
nginx -t
./app doctor --url https://app.example.com
./app doctor --url https://app.example.com --ws-path /_livecell --json
```

配置和 nginx 语法检查都应以 0 退出。发布后确认公网 HTTP 请求可达，WebSocket 返回 101，运维端点没有公开。若启用了 MySQL 或 TiDB，用 `./app db session check --list` 列出会话语句，再用 `./app db session check` 测试目标库。

| 现象 | 优先检查 |
| --- | --- |
| 403 `http_origin_verification_failed` | CDN 写入的回源密钥与当前接收列表 |
| WebSocket 返回 403 | 浏览器的 `Origin` 是否唯一，`Host`、协议与端口是否一致 |
| WebSocket 返回 502 | CDN 回源 SNI、源站证书和业务监听地址 |
| 所有客户端共用限流额度 | 检查可信代理网段和客户端 IP 还原结果 |
| 业务端口探针返回 404 | 改用内网 `9090`。只给上游负载均衡器转发 `/readyz` |
