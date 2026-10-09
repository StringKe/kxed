# deploy

本目录提供部署配置与可观测性资产。Compose、EC2 和 Kubernetes 运行 `examples/full-backend` 生成的同一个 image 或 binary。

业务代码、API、facade 和 artifact 不随部署形态改变。拓扑只由配置决定：`N=1` 是普通 backend 进程，`N>1` 只增加执行面。任何目录下都不存在只在某种部署下才能用的应用写法。

- [Compose](compose/README.md)：`n1`、`nginx`、`caddy`、`split`、`full-stack` 五种拓扑。
- [EC2](ec2/README.md)：systemd 单元、环境预设和私有 VPC 网络。
- [Kubernetes](k8s/README.md)：Kustomize、Ingress、Gateway API 与两阶段回滚。
- [可观测性](observability/README.md)：Prometheus 规则、指标与处置说明。

部署前后继续阅读：[扩容](../docs/SCALING.md) 说明 N>1 的容量与放置，[升级](../docs/UPGRADING.md) 说明破坏性变化的迁移步骤，[已知问题](../docs/KNOWN-ISSUES.md) 列出当前限制。

`split` 拓扑用配置开关把公网连接与后台执行分到不同进程组，不引入第二套 API，也不公开执行类型选择器。

跨越不兼容 wire 变更（如 Fabric Hello version，见 [Fabric 传输](../docs/FABRIC-TRANSPORT.md)）的升级不能滚动：新旧 binary 之间建不成 session，必须先停掉全部实例再启动新 binary。Kubernetes 的做法见 [Kubernetes](k8s/README.md) 的滚动策略一节。

## split 拓扑里的 Resident

Resident 的放置候选集要求进程同时开着 `tasks.execution`。`public` 组关掉了 `tasks.execution`，三种部署的 public 预设因此都已代为设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`，Resident 只落在 `background` 组。要让声明了 `#[resident]` 的应用把 Resident 放在 `public` 进程上，必须同时打开它的 `tasks.execution`，否则 `KXED_CONFIG_CHECK=1` 预检与启动都失败，键间约束见 [配置参考](../docs/CONFIGURATION.md#推导默认值与键间约束)。两项都打开后，`public` 与 `background` 的拆分就只剩公网连接一项区别，先评估是否还需要这套拆分。

## N>1 preset 的共同取值

N>1 preset 另外显式写出下面这些旋钮，取值就是框架默认值，改动只需要改这里：`KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`__GOSSIP_INTERVAL` 与 `__DEAD_NODE_GRACE` 决定判死速度，判死太快会把一次 GC 停顿当成成员离开并触发全量实体迁移，太慢会让接管晚于业务可接受的时延；`KXED__FABRIC__SESSION__RETIRE_DEADLINE` 是运行期被替换 mesh session 的 drain 上界，不参与关停，也不需要小于停机宽限；托管 Resident 的进程还写出 `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY`，它限制一次接管握手同时探测的前任数，再平衡时大量实体同时冷激活且各自向全部前任扇出，无上界会打爆对端 peer credit。`residents.call_retry.*` 不在部署资产里：它的合理取值由应用自己的调用 deadline 与 `residents.placement.lease_tick` 决定，属于应用配置。

进程内 cache 与 session store 在 N>1 下每个进程各存一份：cache 的命中率按进程数摊薄且一个进程上的失效到不了其他进程，session 更严重：同一个用户落到另一个进程就读不到自己的会话。因此组成 mesh 的 manifest 必须写出 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，列出承认按进程分裂的数据（`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`），`tests/deploy/static.sh`、`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 强制这一条。没列出而又落到进程内实现的数据，在带 seeds 启动的进程里让启动失败。各拓扑写哪几项见各自 README。

## 验证

```bash
cargo xtask release --only compose
cargo xtask release --only deploy-static
```

改动本目录任何资产都要跑这两条，另见 `verification-gates` rule 的额外触发条款。`deploy-static` 总是带 `KXED_DEPLOY_DOCKER=1` 运行，本机缺少的 promtool、kubeconform、systemd-analyze、Caddy 与 NGINX 校验改在按 digest 固定的容器里运行。改动部署拓扑时另外运行 `cargo xtask verify-all --only deploy --allow-dirty`：它按 HEAD 构建 image、核对 `org.opencontainers.image.revision`，再跑容器、EC2 proxy 与全部 Compose 拓扑的 smoke，单步命令见 [部署验证](../tests/deploy/README.md)。

image 构建时传入 revision 与版本，`kxed_build_info` 与 image LABEL 都据此标出运行的是哪次提交：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
```

## 数据层运维

### 备份范围

| 数据 | 位置 | 备份 | 丢失的后果 |
|---|---|---|---|
| Task、Cron 与 MapReduce 状态（SQL） | `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children`，各表按 `namespace` 列区分部署 | 必须 | 已接纳未完成的 Task、计划与图状态全部丢失 |
| Task、Cron 与 MapReduce 状态（Redis 或 Valkey） | 前缀为 `kxed:task:{<namespace>}:` 的全部 key，包括 `:format` 标记 | 必须，用该实例的 RDB 或 AOF | 同上；只恢复部分 key 时 `connect` 发现缺少格式标记，按 `CorruptRecord` 拒绝启动 |
| Search 同步 | 业务库里的 `kxed_search_outbox`、`kxed_search_dead_letter`、`kxed_search_import_progress` | 必须，与业务表取同一时间点 | 未同步的变更与 dead letter 丢失，索引与业务表不一致，需要全量重建索引 |
| 认证记录（SQL AuthStore） | `kxed_auth_records`、`kxed_auth_subjects` | 必须 | 已签发的可撤销 token 与 session 全部失效，用户重新登录 |
| Fly 账户 | 应用实现的 `AccountService` 自己的表 | 由应用决定 | 由应用决定 |
| 业务数据 | 应用的业务库 | 由应用决定 | 由应用决定 |
| Redis 上的 HTTP session 与 cache | `SessionPlugin`、`CachePlugin` 的 Redis key | 不需要 | 用户重新登录，cache 冷启动 |

Task 存储的表结构、索引与格式标记见 [Task 存储合同](../capabilities/task/STORAGE.md) 与 [Redis Task 存储](../capabilities/task/REDIS.md)。

### 恢复

1. 把全部 kxed 进程停到 0：Kubernetes 把 overlay 内全部 Deployment 缩到 0 并等 Pod 退出，EC2 在每台实例上 `systemctl stop kxed`。只停一部分时，仍在运行的进程会继续领取、结算与推进 Cron，覆盖刚恢复的数据。
2. 把 Task 存储、业务库与 Search 同步表恢复到同一时间点。Task 与业务数据取自不同时间点时，业务事务与它提交的 Task 可能只恢复了一边。
3. 用原来的 `tasks.storage.namespace` 启动，namespace 不同的进程看不到恢复的数据。

恢复后的行为：快照之后已经完成的 Task 回到未完成状态，租约到期后再执行一次，这与至少一次执行的合同一致，业务副作用必须幂等；快照之后触发过的 Cron occurrence 会再触发：持久计划从恢复的游标起按各自的 misfire 策略处理，缺省 `CronMisfire::CatchUp` 逐个补跑全部积压（每轮每条计划至多 `TaskSettings::cron_catch_up_limit`，即 32 个，分多轮补完），`Latest` 只补最后一个，`Skip` 跳过落后超过 `tasks.cron.misfire_grace` 的部分，见 [Cron 教程的停机积压与重叠](../docs/guide/05-cron.md#停机积压与重叠)；Resident 在下一次调用时由 `activate` 从恢复后的业务存储重建，写入是否被接受仍由业务存储按 fence 的条件写判定。

### 回退到上一版 binary

回退前先确认新 binary 没有写出旧 binary 读不懂的数据或 wire：

| 新版本带来的变化 | 旧 binary 的表现 | 回退前要做的事 |
|---|---|---|
| Task SQL 记录的 `format_version` 变化 | 健康检查与领取遇到其他 `format_version` 的记录返回 `CorruptRecord`，启动失败 | 不能直接回退：先让新 binary 把这类记录全部执行到终态并过结果保留期，或从升级前的备份恢复 |
| Task SQL 表结构新增列或新终态 | 以 [Task 存储合同](../capabilities/task/STORAGE.md) 的降级与回退一节为准 | 按该节处理 |
| Durable 帧版本升级 | 新 binary 能读旧版本的帧（v3 仍能读 v2 与 v1），旧 binary 读不懂新版本写出的帧 | 同 `format_version` 变化 |
| Fabric Hello version 变化 | 新旧进程之间建不成 session | 整批替换：全部停掉再启动旧 binary，不能滚动 |
| dispatch、Task、Event 或 Resident 的业务类型改了字段类型或加了枚举变体 | 业务载荷按字段名编码，这类变化在对端解码时明确失败，不错位执行；`KxedFabricWireShapeMismatch` 只做诊断。只加带 `#[serde(default)]` 的字段或删字段时新旧互通 | 整批替换，或只回退没有改这些业务类型的 release；兼容规则见 [SPEC 第 7.10 节](../docs/SPEC.md#710-载荷编码与兼容) |
| 框架信封布局变化（如 `AppErr` 增减元素） | 旧 -> 新为 502 `dispatch_reply_undecodable`，新 -> 旧静默丢掉多出的字段 | 整批替换。`AppErr`、`Uid`、Resident 帧、Event 信封、Presence 控制帧与成员查询、Task 远端执行请求与应答、Task 控制帧（owner 查询、读结果与取消）、Cron 准入、取消与交接帧、dispatch 请求与应答都有 wire golden（清单见 [FABRIC-TRANSPORT.md](../docs/FABRIC-TRANSPORT.md#wire-golden)），这些类型的布局变化必须抬升 `HELLO_VERSION`，此后表现同「Fabric Hello version 变化」一行；Task 结算唤醒帧没有 golden，它只是唤醒提示，布局变化时由存储轮询兜底，结局不变 |
| 新版本增删或改了 `App::cron`，发布时递增了 `tasks.cron.generation` | 旧进程沿用旧代次时不改写、不取消新版本声明的计划：新版本加的计划只要旧 binary 也注册了它的 Task 类型就继续触发，改过的计划停在新内容 | 要让旧声明重新生效，回退时把 `KXED__TASKS__CRON__GENERATION` 设成比当前更高的值，同一份旧产物不必重新构建；需要保留新计划时改回上一版发布时的代次，不沿用当前值。旧 binary 不认识的 Task 类型的计划不被扫描也不被对账，再升级时按其 misfire 策略处理积压 |

除最后一行要决定代次外，上面几项都不涉及时，回退与升级相同，可以滚动。

产物按 revision 保留，回退时切换到上一份产物，代次在部署配置里改：

- EC2：每个 release 放在 `/opt/kxed/releases/<revision>/`，含 binary 与它的 `kxed.sha256`；`/opt/kxed/bin/kxed-full-backend` 是指向当前 release binary 的符号链接，`kxed.service` 始终执行这个路径。回退时把链接指回上一个 revision、把该 revision 的 `kxed.sha256` 装到 `/etc/kxed/kxed.sha256`，再 `systemctl restart kxed`。安装步骤见 [EC2](ec2/README.md#安装应用)。
- Kubernetes：overlay 固定在 registry digest 上，回退就是用上一版的 digest 重新 apply，或 `kubectl -n kxed rollout undo deployment/<name>`；跨上表中需要整批替换的变化时按 [Kubernetes](k8s/README.md) 滚动策略一节的整批替换执行。

安全约束：运维端口只走私网；`fabric.psk` 与 `fabric.psk_accept` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。

## 来源地址与限流

对外服务 HTTP 的清单都显式写 `KXED__SECURITY__TRUSTED_PROXY__POLICY`：注册了 SecurityPlugin 而业务端口绑在回环之外时，保持缺省 `unset` 会启动失败。限流按来源分桶的前提是入口代理改写 `X-Forwarded-For`，限流取它的最右一项，即唯一一层可信代理亲自追加的对端地址，左侧各项可能由客户端伪造。

| 拓扑 | 取值 | 原因 |
|---|---|---|
| Compose `nginx`、`caddy`、`full-stack`，EC2 的 NGINX、Caddy preset | `forwarded_headers` | 同机代理用对端地址覆盖该 header，每个客户端地址占一个限流桶 |
| Kubernetes `forwarded-headers` overlay（Ingress 与 Gateway API） | `forwarded_headers` | controller 把对端地址追加到 header 末尾，最右一项是 controller 看到的客户端地址；controller 前面还有一层 L4 负载均衡时，要让它保留客户端地址（如 `externalTrafficPolicy: Local` 或 PROXY protocol），否则最右一项是负载均衡节点。apply 前给入口 namespace 打 `kxed.io/http-ingress=true` 标签，不打时经 controller 的 HTTP 全部超时，见 [Kubernetes 部署](k8s/README.md#选择一个最终-overlay) |
| Compose `n1`、`split` 等直连拓扑，Kubernetes 的 `app` 与 `split` 直连 overlay | `peer` | 没有可信代理，header 完全由客户端控制 |

EC2 代理前面还有 ALB 时，代理看到的对端是 ALB 节点，要在代理上配置 ALB 网段的真实来源还原，否则同一 ALB 节点后的客户端共用一个桶。`peer` 拓扑在入口之后时，`security.rate_limit` 实际是整个进程公开 HTTP 与 WebSocket upgrade 的合并上限（默认 100 rps、burst 200），按容量把它调到与 `server.http.max_in_flight` 相称的值；进程收到却不采信的转发头计入 `kxed_security_forwarded_header_ignored_total`。

WebSocket、SSE、流式 gRPC 与业务 TCP 的连接准入按连接对端计来源，不读转发头。经代理接入时全部连接的对端都是代理，所以代理网段要写进 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`，单个客户端的长连接上限改由代理承担；不豁免时全体客户端共用 `max_per_source`（默认 256）一份配额，把它调到 `connections.max` 又让一个客户端能占满整个进程。

| 拓扑 | 豁免网段 | 单客户端上限 |
|---|---|---|
| Compose `nginx`、`full-stack` | 代理所在网络的固定 subnet（`172.31.1.0/24`、`172.31.3.0/24`，与本机网络冲突时用 `KXED_COMPOSE_SUBNET` 覆盖） | `nginx.conf` 的 `limit_conn` 在 HTTP 与 stream 上各限 256 |
| Compose `caddy` | 固定 subnet `172.31.2.0/24`；回环发布的 TCP 经 docker-proxy 以网桥网关为来源，同样在网段内 | Caddy 没有按客户端的连接数上限，需要时改用 NGINX 拓扑或在前面的负载均衡上限制 |
| EC2 NGINX、Caddy preset | 代理经 loopback 转发，落在默认的 `127.0.0.0/8` 里，不需要写这个键 | NGINX preset 的 `limit_conn` 限 256；Caddy preset 同上，没有按客户端的上限，直连的业务 TCP 仍按客户端地址计 `max_per_source` |
| Kubernetes `forwarded-headers` overlay | 写成 kind 的 Pod 网段 `10.244.0.0/16`，部署前在自己的 overlay 里改成集群的 Pod 网段（controller 用 `hostNetwork` 时改成节点网段） | Ingress 的 `nginx.ingress.kubernetes.io/limit-connections: "256"`；Envoy Gateway 的 `connectionLimit` 只限整个 listener 的连接总数，没有按客户端的上限 |

NGINX 的 `$binary_remote_addr` 按完整地址计数，不像框架那样把 IPv6 聚合到 /64，同一 /64 内换后缀的客户端各得一份 256。

## 响应压缩

Compose 与 EC2 的 Caddy 只压缩 CSS、JavaScript、纯文本、JSON、XML、WASM 与 SVG，不压缩 `text/html`：页面同时含反射的用户输入与 CSRF、会话文本时，压缩后的长度会泄露这些文本（BREACH），与应用侧压缩默认关闭的理由相同，见 [`SECURITY.md`](../SECURITY.md)。NGINX 拓扑与 Kubernetes overlay 不压缩响应。

## 运维端口

公开连接开启的进程把 HTTP 或独立 WebSocket 绑在非回环地址（含 `0.0.0.0`、`::`）时，必须同时满足三条，否则启动失败：

- 已注册 `SecurityPlugin`，或设 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`。full-backend 注册了 `SecurityPlugin`。
- 已设 `KXED__SERVER__MANAGEMENT__BIND`。`/healthz`、`/readyz`、`/metrics` 只在这个端口应答，业务端口对它们返回 404。
- 注册了 `SecurityPlugin` 时，`KXED__SECURITY__TRUSTED_PROXY__POLICY` 不是缺省的 `unset`，取值按拓扑见[来源地址与限流](#来源地址与限流)。

`KXED__SERVER__PUBLIC__ENABLED=false` 的 background 进程不做这三条检查，`KXED__SERVER__HTTP__BIND` 上无认证提供同样三个运维端点，绑非回环地址也照常启动。Compose、EC2 与 Kubernetes 的 background 都把它绑在 `127.0.0.1:8080`，原因见 [`SECURITY.md`](../SECURITY.md#http-与-websocket-默认防线)。

image 默认 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`。Compose、EC2 与 Kubernetes 的全部 healthcheck、liveness 脚本、探针与 Prometheus 抓取都指向 `9090`；入口代理只把 `/readyz` 转到 `9090` 供负载均衡器判断就绪，不转发 `/healthz` 与 `/metrics`。

## 密钥生成

部署需要的随机密钥都可以用 `openssl` 生成，不依赖本仓库的 xtask。每个执行面的全部实例共用同一份取值，生成后放进 secret manager、Kubernetes Secret 或 production overlay 文件：

| 配置键 | 要求 | 生成 |
|---|---|---|
| `auth.jwt.secret` | 标准 base64，解码后至少 32 字节 | `openssl rand -base64 48 \| tr -d '\n'` |
| `session.cookie.protection.key_base64` | 标准 base64，解码后至少 64 字节 | `openssl rand 64 \| base64 \| tr -d '\n'` |
| `fabric.psk` | 至少 32 字节 | `openssl rand -hex 32` |
| `fabric.psk_accept` | 只在轮换期间设置，要求同 `fabric.psk` 且与它不同 | `openssl rand -hex 32` |

PSK 的轮换分三阶段滚动重启，流程见 [Fabric 密钥轮换](../docs/FABRIC-TRANSPORT.md#密钥轮换)。

## 进程内 TLS

入口的 NGINX、Caddy、Ingress 或云负载均衡器可以终止 TLS，应用也可以自己终止。进程内 TLS 的部署动作：

1. 构建 image 时给 facade 打开 `tls` feature（aws-lc-rs）或 `tls-ring` feature（ring）。full-backend image 不带这两个 feature，未编入时设 `server.tls.enabled = true` 启动失败。
2. 设 `KXED__SERVER__TLS__ENABLED=true`、`KXED__SERVER__TLS__CERT_PATH` 与 `KXED__SERVER__TLS__KEY_PATH`。默认对 HTTP 与独立 WebSocket 生效，业务 TCP 需另设 `KXED__SERVER__TLS__LISTENERS__TCP=true`。
3. 证书与私钥以只读文件挂载。Kubernetes 用 `kubernetes.io/tls` Secret 卷整卷挂载，不用 `subPath`，否则 kubelet 不更新文件；进程每 `server.tls.reload_interval`（默认 `30s`）轮询文件，证书轮换后新连接换用新证书，不重启进程。启动前的预检（`KXED_CONFIG_CHECK=1`）与启动用同一函数读取证书与私钥并校验配对，挂载路径写错或密钥不匹配时预检失败；证书只在运行时挂载的 image 不做构建期预检，见[打包自有应用](#打包自有应用)。
4. management 端口始终是明文 HTTP/1，探针与 Prometheus 抓取保持 `http://`。
5. Ingress 或 Gateway 在前面时改为 TLS passthrough 或重新加密到 Pod，否则入口仍需要自己的证书。

键的完整取值与指标见 [配置参考](../docs/CONFIGURATION.md)。

## OpenTelemetry 导出

进程内 OTLP 导出的部署动作：

1. 构建 image 时给 facade 打开 `otel` feature。未编入时设 `telemetry.otlp.enabled = true` 启动失败。
2. 设 `KXED__TELEMETRY__SERVICE_NAME`、`KXED__TELEMETRY__OTLP__ENABLED=true` 与 `KXED__TELEMETRY__OTLP__ENDPOINT`（collector 的 http/https 基地址，默认 `http://127.0.0.1:4318`）；collector 要求认证头时把 `telemetry.otlp.headers` 放进只有部署账号可读的配置文件或 secret，值按 secret 处理，错误不回显。
3. OTLP 导出 traces、`http.server.request.duration` 与 `http.server.active_requests` 两项指标，`telemetry.logs.enabled = true` 时另经 `/v1/logs` 导出日志。trace context 随 Event 跨进程帧、Resident 调用与 Task 持久记录和远端执行帧传递，对端的 `event.handle`、`resident.handle`、`task.run` span 与入站请求同属一个 trace。`kxed_*` 与应用指标仍要由 collector 的 prometheus receiver 抓 management 端口的 `/metrics`。
4. Kubernetes 的 `kxed-egress` NetworkPolicy 在 overlay 里放行 collector 端口。

键的完整取值见 [配置参考](../docs/CONFIGURATION.md)。

## 打包自有应用

本目录的 Compose、EC2 与 Kubernetes 资产都运行 full-backend image，写着它的名字、端口与具名监听。自有应用照同样的布局打包后，按下文的[改造清单](#改造清单)改掉这些取值再复用。多阶段 Dockerfile 模板（缓存挂载写法依据 Docker 官方的 Rust 指南 https://docs.docker.com/guides/rust/ 与 https://docs.docker.com/build/cache/optimize/ ）：

```dockerfile
# syntax=docker/dockerfile:1
FROM rust:1.98.1-bookworm AS builder
ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/src/target \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --locked --release --bin my-app \
    && install -D target/release/my-app /out/my-app

FROM debian:bookworm-slim
ARG KXED_REVISION=unknown
LABEL org.opencontainers.image.revision="${KXED_REVISION}"
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 app \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin app \
    && install -d -o 10001 -g 10001 -m 0700 /var/lib/my-app
COPY --from=builder /out/my-app /usr/local/bin/my-app
COPY config /etc/my-app
RUN install -d /etc/my-app/environments/production
WORKDIR /var/lib/my-app
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/my-app \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090 \
    KXED__SECURITY__TRUSTED_PROXY__POLICY=peer
EXPOSE 8080/tcp 9090/tcp
USER 10001:10001
RUN KXED_CONFIG_CHECK=1 /usr/local/bin/my-app
HEALTHCHECK CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/my-app"]
```

- 模板按 full-backend 的形态写：应用给 facade 打开 `security` feature 并注册 `SecurityPlugin`。HTTP 绑在 `0.0.0.0` 而没有注册 `SecurityPlugin` 时，构建期预检报 `is reachable beyond loopback`；没有编入 `security` feature 时，`KXED__SECURITY__TRUSTED_PROXY__POLICY` 还会报 `have no ConfigSection`，两者都让构建期预检失败。照 [README 快速开始](../README.md#快速开始) 写的、不带 `security` 的应用，要么补上这个 feature 并注册 `SecurityPlugin`，要么把 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer` 换成 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`，后者意味着进程不做 `SecurityPlugin` 的 body limit、WebSocket Origin 校验、CSRF、security headers 与限流（见 [SECURITY.md](../SECURITY.md)），只适合前面已有网关承担这些职责的部署。
- 构建时传入 revision：`docker build --build-arg KXED_REVISION="$(git rev-parse HEAD)" -t my-app:local .`。builder 阶段的 `KXED_BUILD_REVISION` 在编译期写进 `kxed_build_info` 的 `revision` label，运行阶段的 LABEL 标在 image 上；不传时两处都是 `unknown`，`deploy/observability` 的 `KxedBuildSkew` 告警认不出新旧版本并存。
- `WORKDIR` 是运行用户可写的目录：默认的 Task 存储文件 `kxed-tasks.sqlite` 按工作目录解析，生产部署仍应把 `tasks.storage.url` 指向共享数据库。
- 提交 `Cargo.lock`，`--locked` 才能构建。应用启用 PostgreSQL 或 MySQL 的 feature 时，根 `Cargo.toml` 还要带上 [README 的 `[patch.crates-io]`](../README.md#依赖补丁)；默认组合与 SQLite 不需要。
- `KXED__SECURITY__TRUSTED_PROXY__POLICY` 按[来源地址与限流](#来源地址与限流)的拓扑表选取；镜像里写 `peer` 是直连的安全缺省，部署在改写转发头的代理之后时由清单覆盖为 `forwarded_headers`。
- `KXED_ENV=production` 要求配置目录里有 `environments/production/` 目录或 `.env.production` 文件，两者都没有时加载配置报 `config environment "production" selected but ... does not exist`，构建期预检失败。git 不跟踪空目录，模板因此在 `COPY config` 之后用 `install -d` 建出这个目录；仓库里已有 `config/environments/production/` 的应用这一行不改变任何内容。应用没有 `config/` 目录时先建一个（可以只放 `.gitkeep`），否则 `COPY config` 失败。
- `RUN KXED_CONFIG_CHECK=1` 在构建期按镜像内的基础配置校验一次，不启动监听，配置错误让构建失败；开启预检的取值、报告与退出码见 [配置预检](../docs/CONFIGURATION.md#配置预检)。它写在 `USER 10001:10001` 之后，以运行用户执行，目录可读性的结论与运行期一致；写在前面时以 root 读取，只有 root 可读的目录会通过预检、运行时才失败。预检会读取 `static_files.mounts` 的目录、`livecell.assets.local_dir` 与 `livecell.assets.publish_dir` 目录、`i18n.dir` 下的 FTL 目录和进程内 TLS 的证书与私钥。注册了 `SeaOrmPlugin`、`ObjectStorePlugin::new()` 或开了 `object_store_uploads()` 的 `LivecellPlugin` 时，预检还会读 `database.url`、`object_store.s3.bucket` 与 `livecell.uploads.token_key_base64`，整段没配也失败（只按类型声明的后两者除外，见 [CONFIGURATION](../docs/CONFIGURATION.md#不在预检范围的项)）。所以只在部署时注入的必填项（数据库 URL、cookie 密钥、运行时挂载的 TLS 证书与私钥、运行时才挂载的资产目录等）不在镜像里时，这一行会让构建失败：删掉它，改为每次启动前用部署注入后的同一份环境跑一次预检，漏注入时预检拦下。full-backend 的 image 就是这种情况：它的 `ENTRYPOINT` 先以 `KXED_CONFIG_CHECK=1` 运行同一个 binary，通过后再 `exec` 正式启动，Compose 与 Kubernetes 用这个 image 时都先预检，失败时容器打印 `config check: FAIL` 报告后退出；EC2 unit 用一条 `ExecStartPre=/usr/bin/env KXED_CONFIG_CHECK=1 ...` 做同一件事。
- `COPY config` 只放基础配置；密钥、数据库 URL、Fabric 的 bind、advertise、seeds 与 PSK 由部署经环境变量或 production overlay 注入，不进 image。

### 改造清单

full-backend 注册了 `App::tcp("main")` 与 `App::udp("main")`，资产因此带着 `KXED__SERVER__TCP__LISTENERS__MAIN__BIND`、`KXED__SERVER__UDP__LISTENERS__MAIN__BIND` 与 9443/9444 端口。没有注册同名监听的应用照抄时，预检报 `server.tcp.listeners.main is configured but no App::tcp("main") is registered`；监听名不同时把 `MAIN` 换成自己的名字（环境变量里写大写）。逐项要改的取值：

| 取值 | Compose | EC2 | Kubernetes |
|---|---|---|---|
| image | 运行前设 `KXED_IMAGE`，删掉或改写 `build` | 不适用 | overlay 的 `images`（`kustomize edit set image kxed-full-backend=<registry>/<name>@sha256:<digest>`） |
| binary 路径 | image 的 `ENTRYPOINT` | `kxed.service` 的 `ExecStartPre` 与 `ExecStart`、`/opt/kxed/bin/kxed-full-backend` 链接 | image 的 `ENTRYPOINT` |
| 配置目录 | image 内 `KXED_CONFIG_DIR` 与 secret 挂载路径；`KXED_ENV=production` 要求其下有 `environments/production/` | env preset 的 `KXED_CONFIG_DIR`、unit 里两条 `test -r` | Secret 挂载路径 `/etc/kxed/environments/production` |
| 具名监听 | 删掉或改名两条 `LISTENERS__MAIN__BIND` 与 9443/9444 的 `ports` | 从复制出的 env preset 删掉或改名两行，代理配置里的 9443/9444 转发一并删除 | 删掉 Deployment 的两条 env 与 `containerPort`、Service 的 9443/9444、Gateway API 的 `tcp-route` 与 `udp-route`，整条删除 `NetworkPolicy/kxed-ingress` 的 `spec.ingress[2]` |
| 名字与 label | `name:` 与服务名 | unit 名与 `/etc/kxed` | `namePrefix` 改资源名；`app.kubernetes.io/name: kxed-full-backend` 出现在 selector、PodDisruptionBudget、NetworkPolicy 与 mesh Service 里，selector 不可变，改名要在首次部署前一次改全 |
| full-backend 专属配置 | 不用 JWT 时 n1、nginx、caddy 删掉 `KXED__AUTH__JWT__SECRET`，split 与 full-stack 删掉各服务挂载的 `auth_config` secret 与顶层 `secrets.auth_config`；没注册 `SessionPlugin` 时再删掉 `KXED__SESSION__COOKIE__*`，split 与 full-stack 另删 `session_config` 的挂载与顶层定义；没注册 `SeaOrmPlugin` 时 split 与 full-stack 删掉 `database_config`，没注册 `RedisPlugin` 时 full-stack 删掉 `redis_config` | 不用 JWT 时删掉 `kxed.service` 里检查 `auth.toml` 的那条 `ExecStartPre=/usr/bin/test -r`，overlay 不再放 `auth.toml` | 不用 JWT 时 `kxed-resources` Secret 去掉 `auth.toml`；没注册 `SeaOrmPlugin`、`RedisPlugin`、`SessionPlugin` 时分别去掉 `database.toml`、`redis.toml`、`session.toml`，没注册 `SessionPlugin` 时再按 `name` 删掉 Deployment 的 `KXED__SESSION__COOKIE__SECURE` env |
| 应用自己的必填项 | `environment` 或 secret 文件 | env preset 或 `/etc/kxed/config/environments/production/` | Secret 或 overlay 的 env |

`auth`、`database`、`redis`、`session` 都是 plugin 的配置段，由编入 binary 的对应 facade feature 认领。自有应用没有编入某个 feature 却照抄了它的取值时，预检报 `config namespaces have no ConfigSection`，所以「full-backend 专属配置」一行要按应用实际选入的 feature 删改。

改法优先叠加，不改仓库里的原文件，升级时才能直接对比上游：

- Compose：在自己的 override 文件里用 `!reset` 去掉不需要的键，例如 `environment: { KXED__SERVER__TCP__LISTENERS__MAIN__BIND: !reset null, KXED__AUTH__JWT__SECRET: !reset null }`；split 拓扑里用 `secrets: !override` 给出不含 `auth_config` 的完整挂载列表，用 `ports: !override` 给出完整的端口列表，运行 `docker compose -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml up`。`!override` 从 Docker Compose 2.24.4 起支持（[Compose Specification 的 merge 一节](https://github.com/compose-spec/compose-spec/blob/main/13-merge.md#replace-value)），这份写法要求 2.24.4 或更新版本，更早的版本在 `docker compose config` 时无法解析这两个标签；`docker compose version --short` 查看版本，`deploy/compose/validate.sh` 按同一下限检查。
- Kubernetes：在自己的 overlay 里引用本目录的 overlay（kxed 的本地克隆或 git 子模块），用 `images` 换 image、`namePrefix` 改资源名，用 strategic merge patch 的 `$patch: delete` 按 `name` 删 env、按 `containerPort` 删端口；Service 与 Gateway API 路由的 9443/9444 用同样的 patch 删除。`NetworkPolicy/kxed-ingress` 的 9443/9444 不能只删端口：那条规则没有 `from`，删光端口后 `ports` 为空，Kubernetes 把它当成对任意来源放行全部端口，7900/7901 与 9090 随之暴露，所以用 JSON patch 整条删除 `spec.ingress[2]`：

  ```yaml
  apiVersion: kustomize.config.k8s.io/v1beta1
  kind: Kustomization
  resources:
    - ../../third_party/kxed/deploy/k8s/app
  namePrefix: my-app-
  images:
    - name: kxed-full-backend
      newName: registry.example.com/my-app
      digest: sha256:<registry 返回的 digest>
  patches:
    - target:
        kind: Deployment
        name: kxed
      patch: |-
        apiVersion: apps/v1
        kind: Deployment
        metadata:
          name: kxed
        spec:
          template:
            spec:
              containers:
                - name: app
                  env:
                    - name: KXED__SERVER__TCP__LISTENERS__MAIN__BIND
                      $patch: delete
                    - name: KXED__SERVER__UDP__LISTENERS__MAIN__BIND
                      $patch: delete
                  ports:
                    - containerPort: 9443
                      $patch: delete
                    - containerPort: 9444
                      $patch: delete
    - target:
        kind: NetworkPolicy
        name: kxed-ingress
      patch: |-
        - op: test
          path: /spec/ingress/2/ports/0/port
          value: 9443
        - op: remove
          path: /spec/ingress/2
  ```

  `kxed-resources` Secret 由 [k8s README](k8s/README.md) 里的 `kubectl create secret` 命令生成，不在 kustomize 资源里：自有应用不用 JWT 时去掉 `--from-file=auth.toml=...`，没注册对应 plugin 时同样去掉 `database.toml`、`redis.toml`、`session.toml` 三项。

- EC2：复制一份 env preset 改成自己的取值，unit 的 `EnvironmentFile` 指向它。

本目录的 `cargo xtask release --only compose`、`--only deploy-static` 只校验仓库里 full-backend 的取值，不能校验自有应用。在自己的仓库里用下面的命令校验，它们只依赖各自的工具，不需要 kxed 的 xtask：

```bash
# Compose：渲染合并后的模型，语法、变量与 !reset 的结果都在这里暴露
docker compose -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml config --quiet
# Kubernetes：渲染 overlay 并按 schema 校验
kubectl kustomize deploy/my-app | kubeconform -strict -summary -
# EC2：校验 unit，再用 unit 的同一份环境、运行用户与工作目录跑预检，相对路径与目录权限的结论才与正式启动一致
systemd-analyze verify /etc/systemd/system/my-app.service
sudo systemd-run --quiet --pipe --wait --property=User=my-app --property=Group=my-app --property=WorkingDirectory=/var/lib/my-app --property=EnvironmentFile=/etc/my-app/my-app.env --setenv=KXED_CONFIG_CHECK=1 /opt/my-app/bin/my-app
# 任一拓扑：用部署时注入的同一组变量跑应用自己的预检
docker run --rm --env-file my-app.env -e KXED_CONFIG_CHECK=1 my-app:local
```

预检以 0 退出才说明配置、具名监听与 plugin 的组合与应用一致；Compose 与 Kubernetes 的渲染命令只检查清单本身。

## Livecell 多进程

Livecell 应用在 N>1 下部署前逐项确认下列动作，合同与原因见 [LIVECELL.md 第 8 节](../docs/LIVECELL.md#8-多进程与部署)：

- Fabric 配置 PSK 与 seeds，page 状态的跨节点转发依赖它，见 [8.2](../docs/LIVECELL.md#82-跨节点透明代理与集群扇出)。
- session 用共享存储：设 `redis.url` 让 `session.backend = "auto"` 选中 Redis，或用 `SessionPlugin::sql(SqlSessionStore::new(..))` 存进共享数据库；认证记录用共享库的 `SqlAuthStore`，见 [AUTH.md](../docs/AUTH.md)。
- `UploadHandler` 写全集群可读的共享存储；`livecell.assets.local_dir` 的内容在全部实例上一致，或用 `livecell.assets.publish_dir` 加 `livecell.assets.base_url` 发布到共享位置，见 [8.4](../docs/LIVECELL.md#84-部署硬约束)。
- 负载均衡不需要会话粘性，但要透传 WebSocket upgrade。
- `livecell.forward.trusted_proxy` 与 `fly.accounts.trusted_proxy` 保持缺省 `inherit`，跟随上文的 `security.trusted_proxy.policy`；本进程没有装载 SecurityPlugin 时再单独设，键说明见 [配置参考](../docs/CONFIGURATION.md)。
- 完整的两进程示例见 [examples/livecell-cluster](../examples/livecell-cluster/README.md)。

## 内存分配器

kxed 的各项内存预算按框架持有的字节计量，进程 RSS 还取决于分配器怎样保留已释放的块。Linux glibc 的 malloc 默认给每个并发分配的线程一个 arena（上限为核数的 8 倍），Tokio 任务在 worker 间迁移时，每个 arena 各自留住接近一份工作集的已释放块且不还给系统。Event 64 MiB 进程预算下用 60 KiB payload 持续超限时，8 核主机上 RSS 每约 40 秒上一个台阶，180 秒内从 25 MiB 涨到约 400 MiB，撤负载后不回落；同一负载设 `MALLOC_ARENA_MAX=2` 后稳定在约 145 MiB，吞吐不变。这类保留会让进程撞到 EC2 unit 的 `MemoryMax=512M` 或 Kubernetes 的 `limits.memory` 被 OOM 杀掉。两处内存上限都按 [Kubernetes 部署的内存公式](k8s/README.md#内存上限) 由框架预算推导，EC2 的 `MemoryMax` 用同一个式子。

本目录的 image（`ENV`）与 EC2 unit（`Environment=`）都设 `MALLOC_ARENA_MAX=2`，Compose 与 Kubernetes 继承 image 的设置。自建 image 或 unit 运行 kxed binary 时同样设置它；改用 jemalloc、mimalloc 等全局分配器的应用以各自分配器的回收参数为准。macOS 的系统分配器不受此影响。

## 内核参数

Task 的 SQL 存储经 sqlx 连接 PostgreSQL 与 MySQL，sqlx 不提供 TCP keepalive 或 `TCP_USER_TIMEOUT`。数据库主机不回 RST 地失联时，已经发出的请求要等内核 TCP 重传耗尽才失败；Linux 由 `net.ipv4.tcp_retries2` 控制，默认 15 约为 15 分钟。建议在运行 kxed 的主机或 Pod 上设为 8（约 100 秒）：EC2 写入 `/etc/sysctl.d/`；Kubernetes 中该参数属于 network namespace，可通过 Pod `securityContext.sysctls` 设置，需要 kubelet 放行 unsafe sysctl。请求已被对端确认、回复丢失时客户端不再发包，重传超时不起作用，连接会一直等下去；自建连接池时，调用方放弃之后仍在独立任务里跑的提交、回滚与带闸门许可的工作只再续跑 `tasks.storage.connect_timeout`（默认 5s），到期丢弃，归还检查超时后连接被直接关闭，不等写缓冲写出，池名额与控制面许可随之交还。注入的连接池没有这道归还检查，不做截断。Redis/Valkey 客户端自带 unresponsive 检查与 TCP keepalive，Linux 上另设 `TCP_USER_TIMEOUT`，不依赖这个参数，见 [Redis Task 存储](../capabilities/task/REDIS.md) 与 [Redis plugin](../plugins/redis/README.md)。
