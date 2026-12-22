# 部署 kxed 应用

首次运行示例可从 [Compose 单实例](compose/README.md#启动) 开始。已有应用先[打包镜像](PACKAGING.md)，再按目标环境部署。参考清单默认运行 [full-backend](../examples/full-backend/README.md)。

## 先选一条路

| 任务 | 操作手册 |
| --- | --- |
| 在 Linux 或 macOS 上安装单个二进制 | [进程守护与测试部署](../docs/how-to/OPERATIONS.md#进程守护与测试部署选型) |
| 本机验证单实例、反向代理、拆分进程或外部存储 | [Docker Compose](compose/README.md) |
| 在云主机安装 systemd 单元和代理 | [EC2](ec2/README.md) |
| 部署多副本、滚动更新或缩回单实例 | [Kubernetes](k8s/README.md) |
| 经过 CDN、负载均衡器或反向代理 | [请求头与 WebSocket](CDN-REVERSE-PROXY-CONTRACT.md) |
| 采集指标或处理告警 | [Prometheus 与 Grafana](observability/README.md) |
| 更换版本、恢复数据 | [升级、备份与恢复](RECOVERY.md) |

## 从部署到恢复

1. 上线前配好[密钥](#密钥生成)、[运维端口](#运维端口)与[来源地址](#来源地址与限流)。多实例另查[扩容条件](../docs/how-to/SCALING.md)。
2. 按环境手册启动。就绪探针返回 200 后，检查一个真实业务接口。确认外部无法访问运维端口，再放行流量。
3. 替换版本前检查[是否允许混跑](RECOVERY.md#不能滚动的升级)，保存数据快照和旧版本摘要。

## 角色与实际监听

启动前先确认进程要接收哪些流量，再核对它要执行的工作。`server.role` 限制进程可承担的职责，`server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 再决定是否启用各项能力。

| 角色 | 主业务入口 | 领取任务与调度 Cron |
| --- | --- | --- |
| `all`（默认） | 按公开入口开关 | 两项分别按开关 |
| `web` | 按公开入口开关 | 两项均关闭 |
| `worker` | 关闭 | 两项分别按开关 |

Compose、Kubernetes 和 EC2 的 `split` 预设靠分项开关区分 `public` 和 `background`，保留默认角色。生产按 `1x all`、`Nx all`、`Nx web + 1x worker` 或 `Nx web + Mx worker` 选型与切换时，优先使用 `server.role`、`server.multi_process` 与 `database.auto_migrate`，详见[四种进程拓扑组合与切换](../docs/how-to/SCALING.md#四种进程拓扑组合与切换)。若插件要求 `worker` 角色（如仅在 worker 绑定的 JSON-RPC 监听），先检查[独立监听](../docs/guide/32-jsonrpc-listener.md)是否在目标进程生效。

## 运维端口

```mermaid
flowchart LR
    client["公网客户端"] -- "HTTP / WS / TCP / UDP" --> edge["反向代理 / Ingress / Gateway"]
    edge -- "业务请求 -> 8080 / 9443 / 9444" --> pub["公网业务端口 (对探针与指标回 404)"]
    edge -- "仅转发 /readyz 供 LB 摘流" --> mgmt["内网运维端口 9090 (/healthz · /readyz · /metrics · /stat)"]
    prom["内网 Prometheus / Kubelet / systemd"] -- "私网或回环抓取与存活探测" --> mgmt
```

当 `server.public.enabled = true` 且 HTTP 或独立 WebSocket 监听非回环地址时，核对以下启动条件。

| 检查项 | 要求 |
| --- | --- |
| 环境 | 显式设 `KXED_ENV=production`，避免加载开发用 Cookie 配置 |
| 监听 | 设置 `KXED__SERVER__MANAGEMENT__BIND`。模板为 `0.0.0.0:9090`。只允许回环或受限私网访问 |
| CSRF 与 Origin | 注册 `SecurityPlugin`。无 Cookie 会话或自行防护的应用才考虑[显式放行](PACKAGING.md#选择安全配置) |
| 反向代理 | 注册安全插件后 `KXED__SECURITY__TRUSTED_PROXY__POLICY` 不能是 `unset` |

业务端口上的 `/healthz`、`/readyz`、`/metrics`、`/stat` 返回 404。入口代理只允许将 `/readyz` 转给管理端口供负载均衡器摘流。不要转发其他运维路径。

后台进程关闭公开入口、配置独立管理地址且没有从 systemd 继承 HTTP 监听时，会跳过主 HTTP 端口。即使配置里有 `127.0.0.1:8080`，也不应依赖该地址探测存活。没有独立管理地址时，主地址仍可承载探针。[排空命令](../docs/how-to/OPERATIONS.md#任务排空与恢复)需要独立管理端口。

## 来源地址与限流

在部署清单中设 `KXED__SECURITY__TRUSTED_PROXY__POLICY`。通用 Compose 和 Kubernetes 模板都不预设该键。

| 部署拓扑 | 策略取值 | 适用依据 |
| --- | --- | --- |
| Compose `nginx`、`caddy`、`full-stack`；EC2 NGINX/Caddy 预设 | `forwarded_headers` | 同机反向代理覆盖或追加真实对端地址到 `X-Forwarded-For` 末尾，按客户端独立限流 |
| Kubernetes `forwarded-headers` overlay（Ingress 与 Gateway API） | `forwarded_headers` | 入口控制器追加客户端 IP（前置 L4 LB 须保留源 IP，入口 namespace 须打 `kxed.io/http-ingress=true` 标签，见 [Kubernetes 部署](k8s/README.md#选择一个最终-overlay)） |
| Compose `n1`、`split` 直连；Kubernetes `app`、`split` 直连 overlay | `peer` | 无可信前置代理，忽略客户端可伪造的转发头（计入 `kxed_security_forwarded_header_ignore_total`） |

- EC2 前若另有 ALB，在代理中只信任 ALB 网段并恢复真实 IP。代理后使用 `peer` 会让其客户端共用限流额度，默认每秒 100 次、突发 200 次。
- TCP 总按连接对端统计 `max_per_source`，默认 256。WebSocket、SSE 和流式 gRPC 仅在 `forwarded_headers` 下按还原的 `ClientIp` 统计。
- 流量经代理且应用仍按连接对端计数时，将受控代理网段加入 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`。在入口按客户端限制并发。

| 部署拓扑 | `EXEMPT_SOURCES` 豁免网段 | 单客户端连接数限制位置 |
| --- | --- | --- |
| Compose `nginx`、`full-stack` | 固定网段 `172.31.1.0/24`、`172.31.3.0/24`（冲突时设 `KXED_COMPOSE_SUBNET`） | `nginx.conf` 在 HTTP 与 stream 各设 `limit_conn` 256（IPv6 按完整地址计，不按 /64 聚合） |
| Compose `caddy` | 固定网段 `172.31.2.0/24` | 标准 Caddy 无按源 IP 连接数上限，需要时换 NGINX 或在前置 LB 限制 |
| EC2 NGINX、Caddy 预设 | 走 `127.0.0.0/8` 默认豁免，无需额外配置 | NGINX `limit_conn` 限 256；Caddy 直连 TCP 仍由应用按客户端 IP 限 `max_per_source` |
| Kubernetes `forwarded-headers` overlay | 默认写 kind Pod 网段 `10.244.0.0/16`，生产必须改为集群真实 Pod 网段（`hostNetwork` 改节点网段） | Traefik `Middleware/kxed-client-limit` 限 `inFlightReq` 256；Envoy Gateway 仅限 listener 总连接数 |

## 密钥生成

同一组实例共用部署密钥。生成后交给密钥管理服务、Kubernetes Secret 或权限受限的生产配置文件。不要把 `fabric.psk` 或 `fabric.psk_accept` 明文写入部署清单。

| 配置键 | 格式与长度要求 | 生成命令 | 轮换方式 |
| --- | --- | --- | --- |
| `auth.jwt.secret` | 标准 base64，解码后 ≥ 32 字节 | `openssl rand -base64 48 \| tr -d '\n'` | 改用 `auth.jwt.keys` 多密钥平滑轮换，见 [认证配置](../crates/plugins/docs/AUTH.md#配置) |
| `app.key` | 标准 base64，解码后 ≥ 64 字节 | `openssl rand 64 \| base64 \| tr -d '\n'` | 经 `app.previous_keys` 三步轮换，见 [crypto 轮换](../crates/core/src/crypto/README.md#轮换) |
| `session.cookie.protection.key` | 可选（默认从 `app.key` 派生）；显式配置时标准 base64，解码后 ≥ 64 字节 | `openssl rand 64 \| base64 \| tr -d '\n'` | 派生值随 `app.key` 轮换；显式旧值放入 `previous_keys`，响应时自动用新 key 重签 |
| `fly.accounts.totp_key` | 可选（默认从 `app.key` 派生）；显式配置时 64 位十六进制字符 | `openssl rand -hex 32` | 旧值放入 `fly.accounts.previous_totp_keys`，删旧 key 前执行 `fly totp rekey` 直至 `unreadable 0` |
| `livecell.uploads.token_key` | 可选（默认从 `app.key` 派生）；显式配置时标准 base64，解码后 ≥ 32 字节 | `openssl rand 32 \| base64 \| tr -d '\n'` | 旧值放入 `livecell.uploads.previous_token_keys`，存量上传记录仍在引用期间保留旧 key |
| `fabric.psk` | 至少 32 字节 | `openssl rand -hex 32` | 按三阶段滚动重启轮换，见 [Fabric 密钥轮换](../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换) |
| `fabric.psk_accept` | 仅轮换窗口内设置，长度要求同 `fabric.psk` 且取值不同 | `openssl rand -hex 32` | 全集群切换完成后移除 |

用户通过两步验证时，`fly.accounts.totp_key` 的旧密文（含历史 hex 格式，期间须保留当期 key）会自动按新 key 重加密。

## 进程守护与状态观测

- 单机执行 `./my-app install`，Linux 用户级服务加 `--user`。重装保留 `.prev`，恢复该文件后用 `service restart` 重启。`uninstall` 保留数据目录。
- 没有系统服务管理器时用 `service run`。systemd 可用 `systemctl status` 看 `Ready`、`Draining`、`Stopping` 和心跳，另用 [HTTP 探活](ec2/kxed-liveness.sh) 检查 `healthz`。
- 自动化发布用 `probe ready --wait` 等待就绪，下线先摘流再用 `drain --wait` 等待后台任务排空。

### 发布前如何判断可以停机

1. 入口进程先从负载均衡器摘流。执行后台工作的实例先确认有可接手的节点。
2. 在待退实例执行 `./app drain --wait`，再用 `./app drain --status` 核对排空状态和在途数量。超时后仍可能处于排空状态。取消发布时按[恢复步骤](../docs/how-to/OPERATIONS.md#任务排空与恢复)重新开放领取。
3. 发出停机信号后观察进程退出、剩余实例的就绪状态与任务接管。模板的 30 秒是外部终止宽限期。连接排空、插件停机及超时资源清理都在消耗这段时间，详见[生命周期](../docs/reference/SPEC.md#13-生命周期)。

## 执行运维命令

[运维命令](../docs/guide/04-commands.md)必须使用服务进程的用户、环境变量、工作目录和挂载。按目标环境任选一条。Kubernetes 先设置 `pod_name`。

```bash
# Compose：进入运行中的 app 容器执行
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend task dead list
# Kubernetes：进入运行中的 Pod 执行
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend task dead list
# EC2：经包装脚本继承 systemd 单元的用户、目录、环境与沙箱属性
sudo /opt/kxed/bin/kxed-command.sh task dead list
```

服务入口执行 `config check`，启动服务时误传 `--json` 或 `--color` 以 64 退出。`exec` 绕过镜像入口。指定子命令的进程连接存储但不领任务、不加入集群。非交互的破坏性命令需要 `--force`。

### 维护模式

使用共享 Task 存储或业务库时，在一个实例执行 `down` 即可。确认输出的作用域是 `shared`。`local` 只影响当前实例。维护期间 `/readyz` 仍返回 200。

```bash
# 选择运行环境对应的一条 down 命令
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
sudo /opt/kxed/bin/kxed-command.sh down --force --retry 60 --secret
# 通过 stdin 传入自定义放行口令，避免进入进程参数（kubectl 须加 -i）
kubectl -n kxed exec -i "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --secret-stdin < maintenance-secret.txt
# 维护结束时在同一环境将 down 及其参数换成 up，例如 EC2
sudo /opt/kxed/bin/kxed-command.sh up
```

`--secret` 生成的放行口令应按凭据保管。自定义口令用 `--secret-stdin` 传入。退出维护后再请求业务接口确认恢复。见[内建命令](../docs/guide/04-commands.md#内建命令)。

## split 拓扑里的 Resident

`public` 组只接入公网，关闭任务执行，并设 `KXED__RESIDENTS__HOSTING__ENABLED=false`。Resident 由 `background` 组承载。若需让 `public` 承载实体，必须同时启用 `tasks.execution`，否则预检和启动均失败。见[键间约束](../docs/reference/CONFIGURATION.md#推导默认值与键间约束)。

## N>1 preset 的共同取值

| 调整目的 | 配置 |
| --- | --- |
| 控制故障发现速度 | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL`、`KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE`。过快会把长停顿误判为离线 |
| 限制旧连接排空时间 | `KXED__FABRIC__SESSION__RETIRE_TIMEOUT` |
| 控制并行接管探测 | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY`。调用重试仍由应用的 `residents.call_retry.*` 决定 |
| 允许实例各自保存状态 | `KXED__FABRIC__ALLOW_PROCESS_LOCAL`。未声明的本地状态会阻止集群、开启 `server.multi_process` 或拆分 `web`/`worker` 角色的进程启动 |

可声明 `session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`、`reliable_push`、`ledger`、`state_machine`、`batch_ingest`、`identity`、`domain_events`。声明后各实例仍然不共享这些数据。见[共享存储](PACKAGING.md#多副本共享状态)。

`tests/deploy/static.sh`、`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 检查参考清单。

## Livecell 多进程

1. 有跨节点转发或广播诉求时配置 `fabric.psk` 与 `fabric.discovery.mode` 或 `fabric.seeds`；无 Fabric 集群的多 `web` / `multi_process` 拓扑下，`livecell.recovery.enabled = "auto"` 自动生效，确保各节点统一 `app.key` 即可在节点停机后原地恢复表单。负载均衡器透传 WebSocket Upgrade，无需会话粘性。
2. 将 `session.backend` 设为 `"redis"` 或 `"database"`，并将[认证记录](../crates/plugins/docs/AUTH.md)写入共享存储。
3. `UploadHandler` 使用共享存储，声明 `UploadLocality::Shared`。各实例 `livecell.assets.local_dir` 内容相同，或通过 `publish_dir` 和 `base_url` 发布到共享位置。
4. 检查 `SecurityPlugin` 还原的来源地址。Livecell 转发和 Fly 登录都使用该地址限流，未注册插件时只能取连接对端。

参见[多进程部署要求](../crates/livecell/docs/LIVECELL.md#8-多进程与部署)与[双进程示例](../examples/livecell-cluster/README.md)。

## 进程内 TLS

1. 启用主包 `tls` 或 `tls-ring`，再设 `KXED__SERVER__TLS__ENABLED=true`。示例默认不编入 TLS，缺 feature 时启动失败。
2. 指定 `KXED__SERVER__TLS__CERT_PATH` 和 `KXED__SERVER__TLS__KEY_PATH`。默认覆盖 HTTP 与独立 WebSocket。业务 TCP 另开 `KXED__SERVER__TLS__LISTENERS__TCP=true`。
3. Kubernetes 用 `kubernetes.io/tls` Secret 只读整卷挂载，避免 `subPath` 阻断更新。`config check` 验证密钥配对，`server.tls.reload_interval` 默认 30s。
4. 前置网关改为 TLS 透传或后端重加密。运维端口仍用明文 HTTP/1，探针和指标采集保留 `http://`。见[配置参考](../docs/reference/CONFIGURATION.md)。

## 响应压缩

Caddy 示例只压缩 CSS、JavaScript、纯文本、JSON、XML、WASM 和 SVG。含用户输入和会话令牌的 HTML 保持不压缩，避免 [BREACH 风险](../SECURITY.md)。NGINX 与 Kubernetes 模板默认关闭压缩。

## OpenTelemetry 导出

启用 `otel` 后配置 `KXED__TELEMETRY__SERVICE_NAME`、`KXED__TELEMETRY__OTLP__ENABLED=true` 和 `KXED__TELEMETRY__OTLP__ENDPOINT`，默认地址 `http://127.0.0.1:4318`。`telemetry.otlp.headers` 放在 Secret 或受保护文件里。Kubernetes 要在 `kxed-egress` 放行 Collector 端口。

在 Collector 确认 traces、`http.server.request.duration` 和 `/metrics` 指标已到达。启用 `telemetry.logs.enabled` 时再查 `/v1/logs`。避免[重复采集](observability/README.md#经-opentelemetry-collector-汇入)。

## 打包自有应用

按[容器打包步骤](PACKAGING.md)准备依赖锁、基础配置和安全策略，使用非 root 用户运行预检。示例镜像仅用于本机验证，生产使用 `@sha256:` 摘要。

### 同源托管 Vite SPA 产物

[将前端产物复制到镜像](PACKAGING.md#同源托管-vite-spa-产物)，在非 root 用户下验证 `index.html` 可读。

## 数据层运维

### 备份范围

[按存储核对表和键](RECOVERY.md#备份范围)，业务、任务与关联记录使用同一时间点。

### 恢复

[停止所有写入后恢复快照](RECOVERY.md#恢复)，先核对任务命名空间，再开放流量。

### 回退到上一版 binary

[检查旧版本能否读取新记录](RECOVERY.md#回退到上一版-binary)。保留旧的镜像摘要、二进制校验和与配置。

## 不能滚动的升级

`HELLO_VERSION` 或 `ENVELOPE_FORMAT` 改变时必须[先停旧版本，再整批启动](RECOVERY.md#不能滚动的升级)。就绪探针不能单独证明版本兼容。

## 内存分配器

参考镜像和 systemd 单元设 `MALLOC_ARENA_MAX=2` 限制 glibc 分配区数量。评估容器内存时同时观察 RSS 和[内存上限](k8s/README.md#内存上限)。其他分配器需单独测量。

## 内核参数

SQL 连接静默断网时，未确认的 TCP 请求可能等待 `net.ipv4.tcp_retries2` 重传耗尽。调整主机参数前先复现断网时的等待时间并评估其他进程的影响。

请求已确认、响应丢失时，框架自建池的归还检查最多等 `tasks.storage.connect_timeout`（默认 5s），超时关闭连接。外部连接池自行处理。另见 [Redis 任务存储](../crates/runtime/docs/REDIS.md)和 [Redis 插件](../crates/plugins/docs/REDIS.md)。

## 验证

在仓库根目录构建 `full-backend`，将版本和提交号写入镜像标签及 `kxed_build_info`。

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
```

下面的本机测试只映射回环地址。镜像使用生产配置，须注入两把密钥。命名卷保留 SQLite 任务库。

```bash
export KXED__AUTH__JWT__SECRET="$(head -c 48 /dev/urandom | base64)"
export KXED__APP__KEY="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
docker run --rm --detach --name kxed-full-backend \
  --env KXED__AUTH__JWT__SECRET \
  --env KXED__APP__KEY \
  --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer \
  --mount type=volume,source=kxed-example-tasks,target=/var/lib/kxed \
  -p 127.0.0.1:8080:8080 -p 127.0.0.1:9090:9090 -p 127.0.0.1:9443:9443 -p 127.0.0.1:9444:9444/udp \
  kxed-full-backend:local
curl --retry 10 --retry-delay 1 --retry-connrefused --fail http://127.0.0.1:9090/readyz
```

成功时 `/readyz` 返回 200。失败时先查 `docker logs kxed-full-backend`，确认注入的密钥和目录权限。验证结束执行 `docker stop kxed-full-backend`。需要访问受保护的接口时，按[示例说明](../examples/full-backend/README.md)生成测试 JWT。

### 校验清单

修改 `deploy/` 后运行[静态检查](../CONTRIBUTING.md#部署和性能验证)。

```bash
cargo xtask release --only compose
cargo xtask release --only deploy-static
```

`deploy-static` 默认设置 `KXED_DEPLOY_DOCKER=1`。缺少本地工具时从 `KXED_SERVICES_REGISTRY` 拉取固定摘要的容器。单容器全协议测试用 `tests/deploy/container-smoke.sh`。改动拓扑后再运行 `cargo xtask verify-all --only deploy --allow-dirty`，见[部署验证](../tests/deploy/README.md)。
