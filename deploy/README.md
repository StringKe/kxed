# deploy

本目录提供部署配置与可观测性资产。Compose、EC2 和 Kubernetes 运行 `examples/full-backend` 生成的同一个 image 或 binary。

业务代码、API、facade 和 artifact 不随部署形态改变。拓扑只由配置决定：`N=1` 是普通 backend 进程，`N>1` 只增加执行面。任何目录下都不存在只在某种部署下才能用的应用写法。

- [Compose](compose/README.md)：`n1`、`nginx`、`caddy`、`split`、`full-stack` 五种拓扑。
- [EC2](ec2/README.md)：systemd 单元、环境预设和私有 VPC 网络。
- [Kubernetes](k8s/README.md)：Kustomize、Ingress、Gateway API 与两阶段回滚。
- [可观测性](observability/README.md)：Prometheus 规则、指标与处置说明。

部署前后继续阅读：[扩容](../docs/SCALING.md) 说明 N>1 的容量与放置，[升级](../docs/UPGRADING.md) 说明破坏性变化的迁移步骤，[已知问题](../docs/KNOWN-ISSUES.md) 列出当前限制。

`split` 拓扑用配置开关把公网连接与后台执行分到不同进程组，不引入第二套 API，也不公开执行类型选择器。

两类升级不能滚动，必须先停掉全部实例再启动新 binary：
- 跨越不兼容 wire 变更（如 Fabric Hello version，见 [Fabric 传输](../docs/FABRIC-TRANSPORT.md)）：新旧 binary 之间建不成 session。
- Task 执行信封格式（`kxed_task::storage::ENVELOPE_FORMAT`）变化：新旧 binary 能组成集群、`/readyz` 照常就绪，但旧 binary 读不懂新格式的 Task 记录，领到后不执行，租约到期再交给其他进程，混跑期间这些 Task 一直等待。新 binary 照常读前一个格式，升级前提交的延迟 Task 在升级后照常执行；隔了不止一个格式或回退时，读不懂的记录用 `task list --foreign-format` 列出、`task cancel --foreign-format --force` 结束。见 [UPGRADING 的 task-followers](../docs/UPGRADING.md#task-followers)、[task-envelope-request-id](../docs/UPGRADING.md#task-envelope-request-id) 与 [task-retry-steps](../docs/UPGRADING.md#task-retry-steps)。

Kubernetes 的做法见 [Kubernetes](k8s/README.md) 的滚动策略一节。新旧版本混跑由 `cargo xtask upgrade-mix` 在本机 docker 上验证，它按两个 revision 的 `HELLO_VERSION` 与 `ENVELOPE_FORMAT` 选择逐台或整批替换。

## split 拓扑里的 Resident

Resident 的放置候选集要求进程同时开着 `tasks.execution`。`public` 组关掉了 `tasks.execution`，三种部署的 public 预设因此都已代为设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`，Resident 只落在 `background` 组。要让声明了 `#[resident]` 的应用把 Resident 放在 `public` 进程上，必须同时打开它的 `tasks.execution`，否则 `config check` 预检与启动都失败，键间约束见 [配置参考](../docs/CONFIGURATION.md#推导默认值与键间约束)。两项都打开后，`public` 与 `background` 的拆分就只剩公网连接一项区别，先评估是否还需要这套拆分。

## N>1 preset 的共同取值

N>1 preset 另外显式写出下面这些旋钮，取值就是框架默认值，改动只需要改这里：`KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`__GOSSIP_INTERVAL` 与 `__DEAD_NODE_GRACE` 决定判死速度，判死太快会把一次 GC 停顿当成成员离开并触发全量实体迁移，太慢会让接管晚于业务可接受的时延；`KXED__FABRIC__SESSION__RETIRE_TIMEOUT` 是运行期被替换 mesh session 的 drain 上界，不参与关停，也不需要小于停机宽限；托管 Resident 的进程还写出 `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY`，它限制一次接管握手同时探测的前任数，再平衡时大量实体同时冷激活且各自向全部前任扇出，无上界会打爆对端 peer credit。`residents.call_retry.*` 不在部署资产里：它的合理取值由应用自己的调用 deadline 与 `residents.placement.lease_renew_interval` 决定，属于应用配置。

进程内 cache 与 session store 在 N>1 下每个进程各存一份：cache 的命中率按进程数摊薄且一个进程上的失效到不了其他进程，session 更严重：同一个用户落到另一个进程就读不到自己的会话。因此组成 mesh 的 manifest 必须写出 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，列出承认按进程分裂的数据（`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`），`tests/deploy/static.sh`、`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 强制这一条。没列出而又落到进程内实现的数据，在带 seeds 启动的进程里让启动失败。各拓扑写哪几项见各自 README。

## 验证

```bash
cargo xtask release --only compose
cargo xtask release --only deploy-static
```

改动本目录任何资产都要跑这两条，另见 [CONTRIBUTING 的部署和性能验证](../CONTRIBUTING.md#部署和性能验证)。`deploy-static` 总是带 `KXED_DEPLOY_DOCKER=1` 运行，本机缺少、或在 PATH 里却运行失败（例如版本管理器没选版本的 shim）的 promtool、kubeconform、systemd-analyze、Caddy 与 NGINX 校验改在按 digest 固定的容器里运行，Docker Hub 上的镜像按仓库根 `.env` 的 `KXED_SERVICES_REGISTRY` 走镜像源。改动部署拓扑时另外运行 `cargo xtask verify-all --only deploy --allow-dirty`：它按 HEAD 构建 image、核对 `org.opencontainers.image.revision`，再跑容器、EC2 proxy 与全部 Compose 拓扑的 smoke，拓扑里的 NGINX、Caddy、PostgreSQL 与 Redis 镜像同样按 `KXED_SERVICES_REGISTRY` 以原 digest 从镜像源拉取，单步命令见 [部署验证](../tests/deploy/README.md)。

image 构建时传入 revision 与版本，`kxed_build_info` 与 image LABEL 都据此标出运行的是哪次提交：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
```

build context 必须是仓库根目录，Cargo workspace 的 path 依赖才可见。本机单容器运行这个 image：

```bash
export KXED__AUTH__JWT__SECRET="$(head -c 48 /dev/urandom | base64)"
export KXED__APP__KEY="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
docker run --rm --detach --name kxed-full-backend \
  --env KXED__AUTH__JWT__SECRET \
  --env KXED__APP__KEY \
  --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer \
  --mount type=volume,source=kxed-example-tasks,target=/var/lib/kxed \
  -p 8080:8080 -p 9090:9090 -p 9443:9443 -p 9444:9444/udp \
  kxed-full-backend:local
```

容器就绪后 `curl --fail http://127.0.0.1:9090/readyz` 以 200 结束，用完 `docker stop kxed-full-backend`。

- image 默认 `KXED_ENV=production`，`.dockerignore` 排除 local overlay，两把密钥都必须注入，缺一个就拒绝启动；给这个容器签 token 用 `cargo xtask full-backend-token --jwt-key-file <保存同一密钥的文件>`。
- 容器里业务端口绑 `0.0.0.0`，`/healthz`、`/readyz` 与 `/metrics` 只在运维端口 `9090` 上应答，见下文「运维端口」；Fabric 仍按 `config/fabric.toml` 绑回环且 `seeds` 为空，所以单容器直接是 N=1 backend。volume 保存默认的 SQLite Task 库。
- `kxed-full-backend:local` 只用于本机，生产 workload 引用 registry 返回的 `@sha256:` digest，多实例的共享 Task 库、私网 Fabric 与 seed 见 [EC2](ec2/README.md) 与 [Kubernetes](k8s/README.md)。

同一 image 的全协议与 SIGTERM 冒烟：

```bash
tests/deploy/container-smoke.sh
```

## 数据层运维

### 备份范围

| 数据 | 位置 | 备份 | 丢失的后果 |
|---|---|---|---|
| Task、Cron 与 MapReduce 状态（SQL） | `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children`，各表按 `namespace` 列区分部署 | 必须 | 已接纳未完成的 Task、计划与图状态全部丢失 |
| Task、Cron 与 MapReduce 状态（Redis 或 Valkey） | 前缀为 `kxed:task:{<namespace>}:` 的全部 key，包括 `:format` 标记 | 必须，用该实例的 RDB 或 AOF | 同上；只恢复部分 key 时 `connect` 发现缺少格式标记，按 `CorruptRecord` 拒绝启动 |
| Search 同步 | 业务库里的 `kxed_search_outbox`、`kxed_search_dead_letter`、`kxed_search_import_progress` | 必须，与业务表取同一时间点 | 未同步的变更与 dead letter 丢失，索引与业务表不一致，需要全量重建索引 |
| 认证记录（SQL AuthStore，含 `AuthPlugin::with_database`、`FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`） | `kxed_auth_records`、`kxed_auth_subjects` | 必须 | 已签发的可撤销 token 与 session 全部失效，用户重新登录 |
| SQL session（`session.backend = "database"`、`SessionPlugin::sql`、`FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`） | 业务库的 `kxed_session_records` | 不需要 | 用户重新登录 |
| Fly 账户（`SeaOrmAccountService`） | 迁移 `m20261011_000001_fly_account_tables` 建出的 `fly_users`、`fly_tenants`、`fly_memberships`、`fly_login_limits`、`fly_recovery_codes` | 必须，与认证记录取同一时间点 | 账户、租户成员关系、TOTP 与恢复码丢失，用户无法登录 |
| Fly 账户（应用自己实现的 `AccountService`） | 应用自己的表 | 由应用决定 | 由应用决定 |
| 认证账户（`AuthPlugin::with_accounts`） | 业务库的 `kxed_users`、`kxed_user_recovery_codes` | 必须，与认证记录取同一时间点 | 账户、TOTP 与恢复码丢失，用户无法登录；与认证记录取自不同时间点时安全戳对不上，已签发的 token 全部失效 |
| 站内信与推送（`NotifyPlugin`） | 业务库的 `kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter` | 必须，与业务表取同一时间点 | 站内信丢失，未投递的推送与死信丢失 |
| 业务数据 | 应用的业务库 | 由应用决定 | 由应用决定 |
| Redis 上的 HTTP session 与 cache | `SessionPlugin`、`CachePlugin` 的 Redis key | 不需要 | 用户重新登录，cache 冷启动 |

Task 存储的表结构、索引与格式标记见 [Task 存储合同](../capabilities/task/STORAGE.md) 与 [Redis Task 存储](../capabilities/task/REDIS.md)。

### 恢复

1. 把全部 kxed 进程停到 0：Kubernetes 把 overlay 内全部 Deployment 缩到 0 并等 Pod 退出，EC2 在每台实例上 `systemctl stop kxed`。只停一部分时，仍在运行的进程会继续领取、结算与推进 Cron，覆盖刚恢复的数据。
2. 把 Task 存储、业务库与 Search 同步表恢复到同一时间点。Task 与业务数据取自不同时间点时，业务事务与它提交的 Task 可能只恢复了一边。
3. 用原来的 `tasks.storage.namespace` 启动，namespace 不同的进程看不到恢复的数据。

恢复后的行为：快照之后已经完成的 Task 回到未完成状态，租约到期后再执行一次，这与至少一次执行的合同一致，业务副作用必须幂等；快照之后触发过的 Cron occurrence 会再触发：持久计划从恢复的游标起按各自的 misfire 策略处理，缺省 `CronMisfire::Latest` 只补最后一个，`CatchUp` 逐个补跑全部积压（每轮每条计划至多 `TaskSettings::cron_catch_up_limit`，即 32 个，分多轮补完），`Skip` 跳过落后超过 `tasks.cron.misfire_grace` 的部分，见 [Cron 教程的停机积压与重叠](../docs/guide/05-cron.md#停机积压与重叠)；Resident 在下一次调用时由 `activate` 从恢复后的业务存储重建，写入是否被接受仍由业务存储按 fence 的条件写判定。

### 回退到上一版 binary

回退前先确认新 binary 没有写出旧 binary 读不懂的数据或 wire：

| 新版本带来的变化 | 旧 binary 的表现 | 回退前要做的事 |
|---|---|---|
| Task SQL 记录的 `format_version` 变化 | 健康检查与领取遇到其他 `format_version` 的记录返回 `CorruptRecord`，启动失败 | 不能直接回退：先让新 binary 把这类记录全部执行到终态并过结果保留期，或从升级前的备份恢复 |
| Task SQL 表结构新增列或新终态 | 以 [Task 存储合同](../capabilities/task/STORAGE.md) 的降级与回退一节为准 | 按该节处理 |
| Durable 帧版本升级 | 新 binary 能读旧版本的帧（v3 仍能读 v2 与 v1），旧 binary 读不懂新版本写出的帧 | 同 `format_version` 变化 |
| Fabric Hello version 变化 | 新旧进程之间建不成 session | 整批替换：全部停掉再启动旧 binary，不能滚动 |
| Task 执行信封格式（`ENVELOPE_FORMAT`）变化 | 能组成集群、`/readyz` 照常就绪，但读不懂新格式的 Task 记录：本版本起的 binary 领到后不执行、不结算，租约到期再交给其他进程，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}` 并写 error 日志；更早的 binary 累计 5 次领取后把它结算为 `Failed`。新 binary 读得懂前一个格式 | 整批替换，不能滚动；回退前先让新 binary 把待执行与重试中的 Task 跑完，回退后仍有读不懂的记录时用 `task list --foreign-format` 列出、`task cancel --foreign-format --force` 结束，见 [Task 存储合同](../capabilities/task/STORAGE.md) 的 TaskService 接入一节 |
| dispatch、Task、Event 或 Resident 的业务类型改了字段类型或加了枚举变体 | 业务载荷按字段名编码，这类变化在对端解码时明确失败，不错位执行；`KxedFabricWireShapeMismatch` 只做诊断。只加带 `#[serde(default)]` 的字段或删字段时新旧互通 | 整批替换，或只回退没有改这些业务类型的 release；兼容规则见 [SPEC 第 7.10 节](../docs/SPEC.md#710-载荷编码与兼容) |
| 框架信封布局变化（如 `AppErr` 增减元素） | 旧 -> 新为 502 `dispatch_reply_undecodable`，新 -> 旧静默丢掉多出的字段 | 整批替换。`AppErr`、`Uid`、Resident 帧、Event 信封、Presence 控制帧与成员查询、Task 远端执行请求与应答、Task 控制帧（owner 查询、读结果与取消）、Cron 准入、取消与交接帧、dispatch 请求与应答都有 wire golden（清单见 [FABRIC-TRANSPORT.md](../docs/FABRIC-TRANSPORT.md#wire-golden)），这些类型的布局变化必须抬升 `HELLO_VERSION`，此后表现同「Fabric Hello version 变化」一行；Task 结算唤醒帧同样有 golden，它只是唤醒提示，解不开时由存储轮询兜底，结局不变 |
| 新版本增删或改了 `App::cron` | 代次缺省是构建时刻（构建环境设了 `SOURCE_DATE_EPOCH` 时取它，这个值必须随发布递增，例如取提交时间；固定为常量的可复现构建每次发布都显式设 `KXED__TASKS__CRON__GENERATION`，否则新旧代次相同，下面的保证不成立），旧 binary 的代次更低，不改写、不取消新版本声明的计划：新版本加的计划只要旧 binary 也注册了它的 Task 类型就继续触发，改过的计划停在新内容 | 需要保留新计划时直接回退；要让旧声明重新生效，回退时把 `KXED__TASKS__CRON__GENERATION` 设成回退时刻的 `date +%s`（大于新版本构建时刻），同一份旧产物不必重新构建；再次发布前删掉这个变量，发布回退之后重新构建的产物，否则新版本对 `App::cron` 的改动不生效，见 [SPEC 第 7.5 节](../docs/SPEC.md#75-trigger-和-cron-occurrence)。旧 binary 不认识的 Task 类型的计划不被扫描也不被对账，再升级时按其 misfire 策略处理积压 |

上表除最后一行（只需决定是否覆盖代次）外每一项都不涉及时，回退与升级相同，可以滚动；Hello version 与执行信封格式都要逐项核对，任一变化都按整批替换执行。

产物按 revision 保留，回退时切换到上一份产物，需要覆盖代次时在部署配置里加：

- EC2：每个 release 放在 `/opt/kxed/releases/<revision>/`，含 binary 与它的 `kxed.sha256`；`/opt/kxed/bin/kxed-example-full-backend` 是指向当前 release binary 的符号链接，`kxed.service` 始终执行这个路径。回退时把链接指回上一个 revision、把该 revision 的 `kxed.sha256` 装到 `/etc/kxed/kxed.sha256`，再 `systemctl restart kxed`。安装步骤见 [EC2](ec2/README.md#安装应用)。
- Kubernetes：overlay 固定在 registry digest 上，回退就是用上一版的 digest 重新 apply，或 `kubectl -n kxed rollout undo deployment/<name>`；跨上表中需要整批替换的变化时按 [Kubernetes](k8s/README.md) 滚动策略一节的整批替换执行。

安全约束：运维端口只走私网；`fabric.psk` 与 `fabric.psk_accept` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。

## 来源地址与限流

full-backend 对外服务 HTTP 的清单都显式写 `KXED__SECURITY__TRUSTED_PROXY__POLICY`：注册了 SecurityPlugin 而业务端口绑在回环之外时，保持缺省 `unset` 会启动失败。Compose `compose/n1/compose.yaml` 与 Kubernetes `k8s/template` 两份通用模板不写这个键，没注册 SecurityPlugin 的应用因此也能直接复用模板；注册了的应用在自己的 override 或 component 里按下表写，[Dockerfile 模板](#打包自有应用)也不在 image 里给缺省值，漏写时预检与启动都失败，不会在代理后静默按 `peer` 运行。限流按来源分桶的前提是入口代理改写 `X-Forwarded-For`，限流取它的最右一项，即唯一一层可信代理亲自追加的对端地址，左侧各项可能由客户端伪造。

| 拓扑 | 取值 | 原因 |
|---|---|---|
| Compose `nginx`、`caddy`、`full-stack`，EC2 的 NGINX、Caddy preset | `forwarded_headers` | 同机代理用对端地址覆盖该 header，每个客户端地址占一个限流桶 |
| Kubernetes `forwarded-headers` overlay（Ingress 与 Gateway API） | `forwarded_headers` | controller 把对端地址追加到 header 末尾，最右一项是 controller 看到的客户端地址；controller 前面还有一层 L4 负载均衡时，要让它保留客户端地址（如 `externalTrafficPolicy: Local` 或 PROXY protocol），否则最右一项是负载均衡节点。apply 前给入口 namespace 打 `kxed.io/http-ingress=true` 标签，不打时经 controller 的 HTTP 全部超时，见 [Kubernetes 部署](k8s/README.md#选择一个最终-overlay) |
| Compose `n1`、`split` 等直连拓扑，Kubernetes 的 `app` 与 `split` 直连 overlay | `peer` | 没有可信代理，header 完全由客户端控制 |

EC2 代理前面还有 ALB 时，代理看到的对端是 ALB 节点，要在代理上配置 ALB 网段的真实来源还原，否则同一 ALB 节点后的客户端共用一个桶。`peer` 拓扑在入口之后时，`security.rate_limit` 实际是整个进程公开 HTTP 与 WebSocket upgrade 的合并上限（默认 100 rps、burst 200），按容量把它调到与 `server.http.max_in_flight` 相称的值；进程收到却不采信的转发头计入 `kxed_security_forwarded_header_ignore_total`。

业务 TCP 的连接准入按连接对端计来源，不读转发头；WebSocket、SSE 与流式 gRPC 的来源与 Security 还原的 `ClientIp` 相同，`trusted_proxy.policy = "forwarded_headers"` 时代理后的每个客户端各占一份 `max_per_source`，其余策略下同样是连接对端。来源是连接对端时，经代理接入的全部连接的对端都是代理，所以代理网段要写进 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`，单个客户端的长连接上限改由代理承担；不豁免时全体客户端共用 `max_per_source`（默认 256）一份配额，把它调到 `connections.max` 又让一个客户端能占满整个进程。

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

公开连接开启的进程把 HTTP 或独立 WebSocket 绑在非回环地址（含 `0.0.0.0`、`::`）时，必须同时满足下列各条，否则启动失败：

- 已注册 `SecurityPlugin`，或在部署清单里显式设 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`。full-backend 注册了 `SecurityPlugin`。放行键只适合不带 cookie 会话、已有其他 CSRF 措施的应用：本目录的参考网关（NGINX、Caddy、Gateway）不做 CSRF 与 Origin 校验，这两项由 `SecurityPlugin` 或应用自己（`SessionPlugin` 同步器令牌）承担。
- 已设 `KXED__SERVER__MANAGEMENT__BIND`。`/healthz`、`/readyz`、`/metrics` 只在这个端口应答，业务端口对它们返回 404；`stat --remote` 读的 `/stat` 也只在这个端口，暴露的内容见 [SECURITY.md](../SECURITY.md)。
- 注册了 `SecurityPlugin` 时，`KXED__SECURITY__TRUSTED_PROXY__POLICY` 不是缺省的 `unset`，取值按拓扑见[来源地址与限流](#来源地址与限流)。
- 已设 `KXED_ENV`。没设时进程按缺省环境 `local` 读配置，读到 `config/environments/local/` 或 `.env.local` 即拒绝启动，因为 local overlay 常关掉 cookie 的 `Secure` 并写 `peer`。参考部署与 Dockerfile 模板都设了 `KXED_ENV=production`，systemd 或裸 binary 部署见[打包自有应用](#打包自有应用)。

`KXED__SERVER__PUBLIC__ENABLED=false` 的 background 进程不做这些检查，`KXED__SERVER__HTTP__BIND` 上无认证提供同样三个运维端点，绑非回环地址也照常启动。Compose、EC2 与 Kubernetes 的 background 都把它绑在 `127.0.0.1:8080`，原因见 [`SECURITY.md`](../SECURITY.md#http-与-websocket-默认防线)。

image 默认 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`。Compose、EC2 与 Kubernetes 的全部 healthcheck、liveness 脚本、探针与 Prometheus 抓取都指向 `9090`；入口代理只把 `/readyz` 转到 `9090` 供负载均衡器判断就绪，不转发 `/healthz` 与 `/metrics`。

## 执行运维命令

应用 binary 带子命令时执行一条[运维命令](../docs/guide/09-commands.md)后退出，例如查看死信、执行迁移或读一个节点的统计。命令进程按自己的环境变量、工作目录与运行用户加载配置，三者要与服务进程相同；登录主机后直接执行 binary 时三者都不同，命令按缺省环境去读另一份配置与存储。

```bash
# Compose：在运行中的 app 容器里执行，继承它的环境、挂载与工作目录
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend task dead list
# Kubernetes：在运行中的 Pod 里执行
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend task dead list
# EC2：包装脚本带上 unit 的运行用户、工作目录与环境文件
sudo /opt/kxed/bin/kxed-command.sh task dead list
# 没有运行中的容器时起一次性容器，环境变量与挂载照服务容器写
docker run --rm --env-file my-app.env my-app:local task list
```

发布前执行 `down` 让全部进程进入维护模式，完成后执行 `up`。维护状态写在共享 Task 存储里，应用没有 Task 声明时写在业务库 `database.url` 的共享控制表里，只需在任一容器、Pod 或 EC2 主机执行一次，输出的 `scope` 为 `shared`；两者都没有时多进程配置下 `down` 拒绝执行，见 [运维命令](../docs/guide/09-commands.md#内建命令)；`/readyz` 维护期间保持 200，负载均衡与 Kubernetes 不会摘除实例。`--secret` 生成随机放行口令，输出的 `bypass` 字段是只给出一次的放行路径。

```bash
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
sudo /opt/kxed/bin/kxed-command.sh down --force --retry 60 --secret
# 自选口令经 stdin 传入，不进 argv；kubectl 要带 -i
kubectl -n kxed exec -i "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --secret-stdin < maintenance-secret.txt
# 发布完成后
sudo /opt/kxed/bin/kxed-command.sh up
```

`docker compose exec` 与 `kubectl exec` 不经 image 的 `ENTRYPOINT`。`docker run` 经过它：full-backend image 的入口脚本与 binary 用同一判定：跳过全局选项后没有命令词，或命令词是 `serve` 时启动服务，启动前带着同一组全局选项预检，`serve --env staging` 与 `--env staging` 都按 staging 预检再启动；启动服务的参数里带 `--json` 或 `--color` 时入口脚本与 binary 一样以 64 退出，不预检。其后有命令词时执行命令，例如 `--env staging task list`，不预检，命令的 stdout 只有结果，`--json` 可以直接接 `jq`。启动档命令会启动全部 plugin 并连接存储，但不领取 Task、不加入集群，服务运行期间可以执行。没有终端时（不带 `-it` 的 `exec`、CI）破坏性命令要带 `--force`。各环境的步骤见 [Compose](compose/README.md#执行运维命令)、[Kubernetes](k8s/README.md#执行运维命令) 与 [EC2](ec2/README.md#执行运维命令)。

## 密钥生成

部署需要的随机密钥都可以用 `openssl` 生成，不依赖本仓库的 xtask。每个执行面的全部实例共用同一份取值，生成后放进 secret manager、Kubernetes Secret 或 production overlay 文件：

| 配置键 | 要求 | 生成 | 轮换方式 |
|---|---|---|---|
| `auth.jwt.secret` | 标准 base64，解码后至少 32 字节 | `openssl rand -base64 48 \| tr -d '\n'` | 改写成 `auth.jwt.keys` 多把 key，见 [认证配置](../docs/AUTH.md#配置) |
| `app.key` | 标准 base64，解码后至少 64 字节 | `openssl rand 64 \| base64 \| tr -d '\n'` | `app.previous_keys` 三步轮换，见 [crypto 轮换](../crates/core/src/crypto/README.md#轮换) |
| `session.cookie.protection.key` | 可不配，从 `app.key` 派生；配了时标准 base64，解码后至少 64 字节 | `openssl rand 64 \| base64 \| tr -d '\n'` | 派生 key 随 `app.key` 轮换；显式值的旧值写 `previous_keys`；旧 key 签的 cookie 在同一响应里按新 key 重签 |
| `fly.accounts.totp_key` | 可不配，从 `app.key` 派生；配了时 64 个十六进制字符 | `openssl rand -hex 32` | 派生 key 随 `app.key` 轮换；显式值的旧值写 `fly.accounts.previous_totp_keys`；旧密文在本人通过两步验证时按新 key 重新加密，删旧 key 前运行 `fly totp rekey` 直到输出 `unreadable 0` |
| `livecell.uploads.token_key` | 可不配，从 `app.key` 派生；配了时标准 base64，解码后至少 32 字节 | `openssl rand 32 \| base64 \| tr -d '\n'` | 派生 key 随 `app.key` 轮换；显式值的旧值写 `livecell.uploads.previous_token_keys`；业务记录还引用旧 key 签发的上传时保留旧 key |
| `fabric.psk` | 至少 32 字节 | `openssl rand -hex 32` | 三阶段滚动重启，见下文 |
| `fabric.psk_accept` | 只在轮换期间设置，要求同 `fabric.psk` 且与它不同 | `openssl rand -hex 32` | 轮换完成后删除 |

PSK 的轮换分三阶段滚动重启，流程见 [Fabric 密钥轮换](../docs/FABRIC-TRANSPORT.md#密钥轮换)。

## 进程内 TLS

入口的 NGINX、Caddy、Ingress 或云负载均衡器可以终止 TLS，应用也可以自己终止。进程内 TLS 的部署动作：

1. 构建 image 时给 facade 打开 `tls` feature（aws-lc-rs）或 `tls-ring` feature（ring）。full-backend image 不带这两个 feature，未编入时设 `server.tls.enabled = true` 启动失败。
2. 设 `KXED__SERVER__TLS__ENABLED=true`、`KXED__SERVER__TLS__CERT_PATH` 与 `KXED__SERVER__TLS__KEY_PATH`。默认对 HTTP 与独立 WebSocket 生效，业务 TCP 需另设 `KXED__SERVER__TLS__LISTENERS__TCP=true`。
3. 证书与私钥以只读文件挂载。Kubernetes 用 `kubernetes.io/tls` Secret 卷整卷挂载，不用 `subPath`，否则 kubelet 不更新文件；进程每 `server.tls.reload_interval`（默认 `30s`）轮询文件，证书轮换后新连接换用新证书，不重启进程。启动前的预检（`config check`）与启动用同一函数读取证书与私钥并校验配对，挂载路径写错或密钥不匹配时预检失败；证书只在运行时挂载的 image 不做构建期预检，见[打包自有应用](#打包自有应用)。
4. management 端口始终是明文 HTTP/1，探针与 Prometheus 抓取保持 `http://`。
5. Ingress 或 Gateway 在前面时改为 TLS passthrough 或重新加密到 Pod，否则入口仍需要自己的证书。

键的完整取值与指标见 [配置参考](../docs/CONFIGURATION.md)。

## OpenTelemetry 导出

进程内 OTLP 导出的部署动作：

1. 构建 image 时给 facade 打开 `otel` feature。未编入时设 `telemetry.otlp.enabled = true` 启动失败。
2. 设 `KXED__TELEMETRY__SERVICE_NAME`、`KXED__TELEMETRY__OTLP__ENABLED=true` 与 `KXED__TELEMETRY__OTLP__ENDPOINT`（collector 的 http/https 基地址，默认 `http://127.0.0.1:4318`）；collector 要求认证头时把 `telemetry.otlp.headers` 放进只有部署账号可读的配置文件或 secret，值按 secret 处理，错误不回显。
3. OTLP 导出 traces、`http.server.request.duration` 与 `http.server.active_requests` 两项指标，以及 management 端口 `/metrics` 上的全部 `kxed_*` 与应用指标（名字与标签不变），`telemetry.logs.enabled = true` 时另经 `/v1/logs` 导出日志。trace context 随 Event 跨进程帧、Resident 调用与 Task 持久记录和远端执行帧传递，对端的 `event.handle`、`resident.handle`、`task.run` span 与入站请求同属一个 trace。collector 只需 OTLP receiver，不必再用 prometheus receiver 抓 `/metrics`。
4. Kubernetes 的 `kxed-egress` NetworkPolicy 在 overlay 里放行 collector 端口。

键的完整取值见 [配置参考](../docs/CONFIGURATION.md)。

## 打包自有应用

把 [`template/Dockerfile`](template/Dockerfile) 与 [`template/.dockerignore`](template/.dockerignore) 复制到应用仓库根目录，再按应用是否注册 `SecurityPlugin` 走下面两条路径之一。两条路径都要求仓库里提交了 `Cargo.lock`，并且有 `config/` 目录（可以只放 `.gitkeep`）。

### 最短路径：不注册 SecurityPlugin

[README 快速开始](../README.md#快速开始) 的默认组合走这条路径，它只适合不带 cookie 会话、已有其他 CSRF 措施的应用。

1. 把 Dockerfile 里的 `my-app` 换成自己的 binary 名，其余不改。
2. 构建 image：

   ```bash
   docker build --build-arg KXED_REVISION="$(git rev-parse HEAD)" -t my-app:local .
   ```

3. 运行时显式放行：

   ```bash
   docker run --detach --name my-app -p 8080:8080 \
     -e KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true my-app:local
   ```

4. 确认就绪，运维端口 `9090` 没有发布到宿主，在容器里读：

   ```bash
   docker exec my-app curl --fail --silent http://127.0.0.1:9090/readyz
   ```

### 最短路径：注册了 SecurityPlugin

1. 换掉 binary 名之后，把 Dockerfile 预检行的前缀改成来源地址策略：

   ```dockerfile
   RUN KXED__SECURITY__TRUSTED_PROXY__POLICY=peer /usr/local/bin/my-app config check
   ```

2. 构建命令与上一条路径相同。
3. 运行时写明来源地址策略，直连写 `peer`，在改写转发头的代理之后写 `forwarded_headers`：

   ```bash
   docker run --detach --name my-app -p 8080:8080 \
     -e KXED__SECURITY__TRUSTED_PROXY__POLICY=peer my-app:local
   ```

4. 就绪检查与上一条路径相同。

部署到 Compose、Kubernetes 或 EC2 时再按[改造清单](#改造清单)逐行核对。下面各小节是每一步背后的规则，出错时按小节查。

### 模板与通用清单的范围

- Compose 的 `compose/n1/compose.yaml` 与 Kubernetes 的 `k8s/template` 是不绑定 full-backend 的通用模板，只带 HTTP、运维端口、Task 存储与 Fabric 这些框架自己的 section，不带任何 plugin 的取值；full-backend 的具名监听、JWT、session 与 `security.trusted_proxy.policy` 由 `compose/n1/full-backend.yaml` 与 `k8s/full-backend` component 叠加，只追加不删除。
- 自有应用把多阶段 Dockerfile 模板 [`template/Dockerfile`](template/Dockerfile) 与配套的 [`template/.dockerignore`](template/.dockerignore) 一起复制到应用仓库根目录，把 `my-app` 换成自己的 binary 名后打包。
- `.dockerignore` 让本机的 `target/`、`.git`、`.env*`、`cargo run` 留下的 `kxed-tasks.sqlite*` 不进 build context，`config/environments/local` 不进镜像，Docker 只读取 build context 根目录的这个文件。
- 镜像内的配置目录 `/etc/kxed` 与数据目录 `/var/lib/kxed` 和两份通用模板一致，部署清单再按下文的[改造清单](#改造清单)逐行核对。
- 模板的缓存挂载写法依据 Docker 官方的 Rust 指南 https://docs.docker.com/guides/rust/ 与 https://docs.docker.com/build/cache/optimize/ 。

### 放行键与预检行的前缀

- 镜像不带 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY`。业务端口离开回环而没有注册 `SecurityPlugin` 时进程启动失败，这条防线默认开着。
- 模板的预检行按 [README 快速开始](../README.md#快速开始) 的默认组合（不注册 `SecurityPlugin`）写成 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true /usr/local/bin/my-app config check`，只在构建期这一条 `RUN` 上临时放行。默认组合的应用运行时要在部署清单里显式写这一项（`docker run -e`、Compose override 或 Kubernetes overlay，见改造清单），也可以取消模板里那行 `ENV` 的注释写进镜像。
- 放行后进程不做 `SecurityPlugin` 的 WebSocket Origin 校验、无状态 CSRF、CORS、security headers 与限流（见 [SECURITY.md](../SECURITY.md)），本目录的参考网关也不做 CSRF 与 Origin 校验，所以放行只适合不带 cookie 会话、已有其他 CSRF 措施的应用；用 cookie 会话的应用注册 `SecurityPlugin`，或在每个写路由上校验 `SessionPlugin` 的同步器令牌（见 [AUTH.md](../docs/AUTH.md#应用责任)）。
- 注册了 `SecurityPlugin` 的应用（如 full-backend）把预检行的前缀换成 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`；不换时构建期预检报 `security.trusted_proxy.policy is unset`。反过来，没编入 `security` 的应用写了这个前缀，预检报 `have no ConfigSection`，编入了但不注册的报 `this App does not register`。
- 两份通用模板不带 `security` 的任何键，放行键在模板里是注释掉的一行，由应用自己的 override 或 overlay 写；EC2 preset 的写法见改造清单下的 EC2 一项。
- `cargo xtask release --only deploy-template` 按上面两条最短路径各构建一次 `my-app` 工程并检查 `9090` 上的 `/readyz`：默认组合复制 `examples/hello`，以 `docker run -e KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` 运行；注册了 `SecurityPlugin` 的变体开 facade feature `security`，先确认不换前缀时构建期预检报 `security.trusted_proxy.policy is unset`，再把前缀换成 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer` 构建，以同一项 `docker run -e` 运行。

### 构建参数、数据目录与依赖锁

- 构建时传入 revision：`docker build --build-arg KXED_REVISION="$(git rev-parse HEAD)" -t my-app:local .`。builder 阶段的 `KXED_BUILD_REVISION` 在编译期写进 `kxed_build_info` 的 `revision` label，运行阶段的 LABEL 标在 image 上；不传时两处都是 `unknown`，`deploy/observability` 的 `KxedBuildRevisionMismatch` 告警认不出新旧版本并存。
- `/var/lib/kxed` 是镜像里预先建好、归运行用户 10001 所有的数据目录，也是 `WORKDIR`：默认的 Task 存储文件 `kxed-tasks.sqlite` 按工作目录解析，Compose 通用模板把命名卷挂在这个目录、把 `tasks.storage.url` 设为其下的 `tasks.sqlite`。多实例部署把 `tasks.storage.url` 指向共享数据库。
- Docker 第一次挂载空命名卷时沿用镜像里这个目录的属主；镜像里没有这个目录时卷由 root 创建，只读根文件系统下的 10001 写不进去，构建期预检照样通过，启动时打开 Task 存储失败，所以改目录时要和改造清单的「数据目录」一行一起改。
- 提交 `Cargo.lock`，`--locked` 才能构建。应用启用 PostgreSQL 或 MySQL 的 feature 时，根 `Cargo.toml` 还要带上 [README 的 `[patch.crates-io]`](../README.md#依赖补丁)；默认组合与 SQLite 不需要。
- `COPY config` 只放基础配置；密钥、数据库 URL、Fabric 的 bind、advertise、seeds 与 PSK 由部署经环境变量或 production overlay 注入，不进 image。

### 来源地址策略不进镜像

- 注册了 `SecurityPlugin` 的应用，`KXED__SECURITY__TRUSTED_PROXY__POLICY` 不进镜像，只在构建期预检那一条 `RUN` 里临时设为 `peer`。部署清单按[来源地址与限流](#来源地址与限流)的拓扑表写：直连写 `peer`，接入 Ingress、Gateway 或任何改写转发头的代理时写 `forwarded_headers`，见改造清单。
- 清单漏写时取值是缺省的 `unset`，业务端口绑在回环之外的进程预检与启动都失败，所以直接 `docker run my-app:local` 也要带 `-e KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`。
- `config/` 下的基础配置会随 `COPY config` 进入镜像，`config/security.toml` 因此不写 `policy`；本机开发要的 `peer` 写在 `config/environments/local/security.toml`，配套的 `.dockerignore` 把 local overlay 排除在 build context 之外，写法照 `examples/full-backend` 与 [Fly 教程](../docs/FLY-GUIDE.md)。

### 环境与配置目录

- `KXED_ENV=production` 要求配置目录里有 `environments/production/` 目录，或工作目录（镜像里是 `WORKDIR /var/lib/kxed`）里有 `.env.production` 文件，加载规则见 [CONFIGURATION](../docs/CONFIGURATION.md)；两者都没有时加载配置报 `config environment "production" selected but ... does not exist`，构建期预检失败。`.dockerignore` 排除全部 `.env.*`，镜像不带这个文件。
- git 不跟踪空目录，模板因此在 `COPY config` 之后用 `install -d` 建出 `environments/production/`；仓库里已有 `config/environments/production/` 的应用这一行不改变任何内容。
- 应用没有 `config/` 目录时先建一个（可以只放 `.gitkeep`），否则 `COPY config` 失败。
- 不用模板、把 binary 与 `config/` 直接拷到主机上用 systemd 运行时同样要设 `KXED_ENV`：缺省环境是 `local`，读到 local overlay 的公开连接进程在业务端口绑在回环之外时，预检与启动都失败；release 构建即使绑在回环、由同机反向代理对外，也同样失败。

### 构建期预检与启动时预检

- 预检行 `RUN ... my-app config check` 在构建期按镜像内的基础配置校验一次，不启动任何 plugin、不绑定端口，配置错误让构建失败；报告与退出码见 [配置预检](../docs/CONFIGURATION.md#配置预检)。
- 预检行写在 `USER 10001:10001` 之后，以运行用户执行，目录可读性的结论与运行期一致；写在前面时以 root 读取，只有 root 可读的目录会通过预检、运行时才失败。
- 预检会读取 `static_files.mounts` 的目录、`livecell.assets.local_dir` 与 `livecell.assets.publish_dir` 目录、`i18n.dir` 下的 FTL 目录和进程内 TLS 的证书与私钥。注册了 `SeaOrmPlugin`、`ObjectStorePlugin::new()` 或开了 `with_object_store_uploads()` 的 `LivecellPlugin` 时，预检还会读 `database.url`、`object_store.s3.bucket` 与上传 token 的密钥（`livecell.uploads.token_key`，没配时从 `app.key` 派生），没有取值也失败（只按类型声明的后两者除外，见 [CONFIGURATION](../docs/CONFIGURATION.md#不在预检范围的项)）。
- 只在部署时注入的必填项（数据库 URL、`app.key`、运行时挂载的 TLS 证书与私钥、运行时才挂载的资产目录等）不在镜像里时，这一行会让构建失败：删掉它，改为每次启动前用部署注入后的同一份环境跑一次预检，漏注入时预检拦下。
- full-backend 的 image 就是这种情况：它的 `ENTRYPOINT` 是 [`entrypoint.sh`](../examples/full-backend/entrypoint.sh)，容器要启动服务时先运行同一个 binary 的 `config check`，命令行上的全局选项原样带进预检，通过后再 `exec` 正式启动，Compose 与 Kubernetes 用这个 image 时都先预检，失败时容器打印 `config check: FAIL` 报告后退出；传运维命令（如 `docker run <image> task list`、`about`）或 `--help`、`--version` 时直接 `exec`，不预检，stdout 只有命令的结果，配置有误时离线命令照样能用。
- 自有应用要在启动时预检，把这个脚本与 Dockerfile 里的 `COPY`、`ENTRYPOINT` 两行一起复制，改掉脚本里的 binary 路径。
- EC2 unit 在 `ExecStart` 里做同一件事：先运行 `config check`，通过后 `exec` 服务；配置错误时主进程的退出状态是 78，`RestartPreventExitStatus=78` 不让 systemd 重启它，见 [EC2 部署](ec2/README.md#存活探测与自动重启)。

### 改造清单

Compose 与 Kubernetes 的通用模板要逐行核对下表，只追加，不删除任何条目；「进程内数据面」、`security.trusted_proxy.policy` 与「不注册 SecurityPlugin」三行在条件成立时必须改，漏改时进程在预检与启动时失败：

| 取值 | Compose（`compose/n1/compose.yaml`） | Kubernetes（`k8s/template`） |
|---|---|---|
| image | 运行前设 `KXED_IMAGE` | overlay 的 `images`（`kustomize edit set image kxed-app=<registry>/<name>@sha256:<digest>`；模板的占位 image 是 `kxed-app:local`） |
| selector 标签 | 不涉及 | 模板的 `app.kubernetes.io/name` 是中性名 `kxed-app`，单个应用可以不改；同一 namespace 部署多个应用时在 overlay 的 `labels` 里写 `includeSelectors: true` 换成各自的应用名，写法照 `k8s/full-backend` |
| 名字 | `docker compose --project-name my-app` | `namespace` 换 namespace，`namePrefix` 改资源名，同时把 `KXED__FABRIC__SEEDS` 改成新的 mesh Service 地址；`KXED__TASKS__STORAGE__NAMESPACE` 与 `KXED__FABRIC__CLUSTER__ID` 换成应用自己的名字，和其他应用共用一个 Task 库时 namespace 不同才不会互相扫描、领取对方的记录（见下例） |
| 配置目录 | image 的 `KXED_CONFIG_DIR` 照 Dockerfile 模板用 `/etc/kxed`；`KXED_ENV=production` 要求其下有 `environments/production/` | `kxed-resources` Secret 挂在 `/etc/kxed/environments/production`，image 的 `KXED_CONFIG_DIR` 照模板用 `/etc/kxed` 时不改 |
| 数据目录与 Task 存储 | 命名卷挂在 `/var/lib/kxed`，`KXED__TASKS__STORAGE__URL` 是其下的 SQLite 文件；image 照 Dockerfile 模板建好归 10001 的 `/var/lib/kxed` 时不改，改用共享库时在 override 里覆盖这个 URL | URL 来自 `kxed-task-storage` Secret 的 `url`，指向全部副本共用的数据库 |
| 进程内数据面 | 单进程、没有 seeds，不需要改 | 模板是 3 副本带 seeds，`KXED__FABRIC__ALLOW_PROCESS_LOCAL` 只写 `cache`。注册了 `SecurityPlugin`（限流计数）或 `SessionPlugin`（session store）的应用二选一，否则带 seeds 的 Pod 在预检与启动时失败、持续 CrashLoop：一是 facade 打开 `cluster-backends`（或逐项 `session-redis`、`cache-redis`、`security-redis`）、在 `App` 上注册 `RedisPlugin`、在 `kxed-resources` 的 `redis.toml` 写 `url`，并把 `KXED__SESSION__BACKEND`、`KXED__CACHE__BACKEND`、`KXED__SECURITY__RATE_LIMIT__BACKEND` 写成 `redis`，缺前三步时预检与启动报出缺的那一项；session 另可编入 `session` 加任一 `seaorm-*`、注册连共享库的 `SeaOrmPlugin` 并设 `session.backend = "database"`，限流仍只有 Redis 或承认按进程计数两条路；二是在自己的 component 里把这个变量覆盖为 `cache,rate_limit`（有 session 时再加 `session`），承认按进程分裂，代价见 [N>1 preset 的共同取值](#n1-preset-的共同取值)，列进去只让进程能启动，`KxedSecurityRateLimitProcessLocal` 告警照常成立。session 按进程分裂时同一用户落到另一个 Pod 就丢了登录态，对外服务的多副本应用选第一种 |
| `security.trusted_proxy.policy` | 模板与 image 都不写。注册了 `SecurityPlugin` 的应用必写：在 override 里直连写 `peer`（照 `compose/n1/full-backend.yaml`），接入 NGINX、Caddy 等改写转发头的代理时写 `forwarded_headers` | 模板与 image 都不写。注册了 `SecurityPlugin` 的应用必写：在自己的 component 里直连写 `peer`（照 `k8s/full-backend`）；接入自有 Ingress、Gateway API 或云负载均衡器的 HTTP 转发时写 `forwarded_headers`，写法照 `k8s/forwarded-headers`（它同时收窄 `8080` 的来源并豁免 Pod 网段的连接准入）。漏写时取值是 `unset`，预检与启动都失败，不会以 `peer` 静默运行让全部客户端共用代理地址的一个限流桶 |
| 不注册 SecurityPlugin | 模板与 image 都不写。不带 cookie 会话、已有其他 CSRF 措施的应用在 override 的 `environment` 里写 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY: "true"`（模板里有注释掉的同一行）；漏写时启动失败 | 模板与 image 都不写。同样条件的应用在自己的 component 里追加 env `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`；漏写时启动失败，Pod 持续 CrashLoop。带 cookie 会话的应用改为注册 `SecurityPlugin` |
| 应用自己的必填项与具名监听 | 自己的 override 文件追加 `environment` 与 `ports`，写法照 `compose/n1/full-backend.yaml` | 自己的 component 追加 env、`containerPort`、Service 与 `kxed-ingress` 的整条规则，写法照 `k8s/full-backend` |

模板只带框架自己的 section，不带任何 plugin 的取值；应用编入的 plugin 要的配置（`auth`、`database`、`session` 等）由自己的 override、component 或 Secret 文件追加，没编入 feature 却写了它的取值时预检报 `config namespaces have no ConfigSection`。Kubernetes 的 `kxed-resources`、`kxed-task-storage`、`kxed-fabric` 三个 Secret 按 [k8s README](k8s/README.md) 的 `kubectl create secret` 命令创建，`kxed-resources` 只放应用实际用到的文件。

- Compose：`docker compose --project-name my-app -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml up`。full-backend 自己就是这样叠加 `compose/n1/full-backend.yaml` 运行的；nginx、caddy、split、full-stack 四个拓扑仍按 full-backend 写成，用作代理与多进程的参考。
- Kubernetes：在自己的 overlay 里引用 `k8s/template`（kxed 的本地克隆或 git 子模块）。selector 标签 `app.kubernetes.io/name` 按下例换成应用自己的名字，Deployment、Service、PDB 与 NetworkPolicy 的选择器随之一起改；mesh Service 的 DNS 名随 `namespace` 与 `namePrefix` 变化，`KXED__FABRIC__SEEDS` 要按名字替换成新地址，Task 存储 namespace 与 cluster id 同时换成应用自己的名字：

  ```yaml
  apiVersion: kustomize.config.k8s.io/v1beta1
  kind: Kustomization
  resources:
    - ../../third_party/kxed/deploy/k8s/template
  namespace: my-app
  namePrefix: my-app-
  labels:
    - pairs:
        app.kubernetes.io/name: my-app
      includeSelectors: true
  images:
    - name: kxed-app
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
                    - name: KXED__FABRIC__SEEDS
                      value: my-app-kxed-mesh.my-app.svc.cluster.local:7901
                    - name: KXED__TASKS__STORAGE__NAMESPACE
                      value: my-app-production
                    - name: KXED__FABRIC__CLUSTER__ID
                      value: my-app-production
  ```

  要对外提供业务 TCP、UDP 时照 `k8s/full-backend` 写一个 component：入站规则用 JSON patch `op: add`、`path: /spec/ingress/-` 整条追加，带上端口。不要在已有规则上删端口，`ports` 为空的规则在 Kubernetes 里对任意来源放行全部端口。
- EC2：env preset 与 unit 按 full-backend 写成，systemd 没有叠加层，复制后按应用删改。复制一份 preset，删去 `LISTENERS__MAIN__BIND` 两行（代理配置里的 9443/9444 转发一并删除），`KXED__FABRIC__CLUSTER__ID` 换成应用自己的名字；没有注册 `SecurityPlugin` 的应用（含编入了 `security` 但不注册的）再删去 `KXED__SECURITY__TRUSTED_PROXY__POLICY` 一行，preset 的 HTTP 绑在回环，不需要 `ALLOW_WITHOUT_SECURITY`。执行运维命令的包装脚本 `ec2/kxed-command.sh` 一并复制，binary 路径换成自己的，每个 `--property` 与 unit 里的同名行保持相同，含沙箱属性。unit 改 binary 路径、`EnvironmentFile` 与检查 `auth.toml` 的 `ExecStartPre=/usr/bin/test -r`，overlay `tasks.toml` 的 `namespace` 同样换成应用自己的名字。

本目录的 `cargo xtask release --only compose`、`--only deploy-static` 只校验仓库里 full-backend 的取值，不能校验自有应用。在自己的仓库里用下面的命令校验，它们只依赖各自的工具，不需要 kxed 的 xtask：

```bash
# Compose：渲染合并后的模型，语法与变量的问题都在这里暴露
docker compose -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml config --quiet
# Kubernetes：渲染 overlay 并按 schema 校验
kubectl kustomize deploy/my-app | kubeconform -strict -summary -
# EC2：校验 unit，再经复制并改好的包装脚本跑预检，它带 unit 的环境、运行用户、工作目录与沙箱，结论才与正式启动一致
systemd-analyze verify /etc/systemd/system/my-app.service
sudo /opt/my-app/bin/kxed-command.sh config check
# 任一拓扑：用部署时注入的同一组变量跑应用自己的预检
docker run --rm --env-file my-app.env my-app:local config check
```

预检以 0 退出才说明配置、具名监听与 plugin 的组合与应用一致；Compose 与 Kubernetes 的渲染命令只检查清单本身。

## Livecell 多进程

Livecell 应用在 N>1 下部署前逐项确认下列动作，合同与原因见 [LIVECELL.md 第 8 节](../docs/LIVECELL.md#8-多进程与部署)：

- Fabric 配置 PSK 与 seeds，page 状态的跨节点转发依赖它，见 [8.2](../docs/LIVECELL.md#82-跨节点透明代理与集群扇出)。
- session 用共享存储：设 `redis.url` 并写 `session.backend = "redis"`，或设 `session.backend = "database"`（feature `session` 加任一 `seaorm-*`，注册 `SeaOrmPlugin`）存进它连接的共享库；认证记录用 `AuthPlugin::new().with_database(accounts)` 存进同一个共享库，Fly 应用用 `FlyAccountPlugin::seaorm(base, home)` 同时覆盖账户、认证记录与 session，见 [AUTH.md](../docs/AUTH.md)。
- `UploadHandler` 写全集群可读的共享存储；`livecell.assets.local_dir` 的内容在全部实例上一致，或用 `livecell.assets.publish_dir` 加 `livecell.assets.base_url` 发布到共享位置，见 [8.4](../docs/LIVECELL.md#84-部署硬约束)。
- 负载均衡不需要会话粘性，但要透传 WebSocket upgrade。
- Livecell 转发准入与 Fly 登录来源读 SecurityPlugin 按上文 `security.trusted_proxy` 还原的客户端地址，没有单独的代理配置；本进程没有注册 SecurityPlugin 时两处只能取连接对端，见 [SECURITY.md](../SECURITY.md)。
- 完整的两进程示例见 [examples/livecell-cluster](../examples/livecell-cluster/README.md)。

## 内存分配器

kxed 的各项内存预算按框架持有的字节计量，进程 RSS 还取决于分配器怎样保留已释放的块。Linux glibc 的 malloc 默认给每个并发分配的线程一个 arena（上限为核数的 8 倍），Tokio 任务在 worker 间迁移时，每个 arena 各自留住接近一份工作集的已释放块且不还给系统。Event 64 MiB 进程预算下用 60 KiB payload 持续超限时，8 核主机上 RSS 每约 40 秒上一个台阶，180 秒内从 25 MiB 涨到约 400 MiB，撤负载后不回落；同一负载设 `MALLOC_ARENA_MAX=2` 后稳定在约 145 MiB，吞吐不变。这类保留会让进程撞到 EC2 unit 的 `MemoryMax=512M` 或 Kubernetes 的 `limits.memory` 被 OOM 杀掉。两处内存上限都按 [Kubernetes 部署的内存公式](k8s/README.md#内存上限) 由框架预算推导，EC2 的 `MemoryMax` 用同一个式子。

本目录的 image（`ENV`）与 EC2 unit（`Environment=`）都设 `MALLOC_ARENA_MAX=2`，Compose 与 Kubernetes 继承 image 的设置。自建 image 或 unit 运行 kxed binary 时同样设置它；改用 jemalloc、mimalloc 等全局分配器的应用以各自分配器的回收参数为准。macOS 的系统分配器不受此影响。

## 内核参数

Task 的 SQL 存储经 sqlx 连接 PostgreSQL 与 MySQL，sqlx 不提供 TCP keepalive 或 `TCP_USER_TIMEOUT`。数据库主机不回 RST 地失联时，已经发出的请求要等内核 TCP 重传耗尽才失败；Linux 由 `net.ipv4.tcp_retries2` 控制，默认 15 约为 15 分钟。建议在运行 kxed 的主机或 Pod 上设为 8（约 100 秒）：EC2 写入 `/etc/sysctl.d/`；Kubernetes 中该参数属于 network namespace，可通过 Pod `securityContext.sysctls` 设置，需要 kubelet 放行 unsafe sysctl。请求已被对端确认、回复丢失时客户端不再发包，重传超时不起作用，连接会一直等下去；自建连接池时，调用方放弃之后仍在独立任务里跑的提交、回滚与带闸门许可的工作只再续跑 `tasks.storage.connect_timeout`（默认 5s），到期丢弃，归还检查超时后连接被直接关闭，不等写缓冲写出，池名额与控制面许可随之交还。注入的连接池没有这道归还检查，不做截断。Redis/Valkey 客户端自带 unresponsive 检查与 TCP keepalive，Linux 上另设 `TCP_USER_TIMEOUT`，不依赖这个参数，见 [Redis Task 存储](../capabilities/task/REDIS.md) 与 [Redis plugin](../plugins/redis/README.md)。
