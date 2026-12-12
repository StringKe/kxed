# 部署概览

同一份 kxed 应用 image 或 binary 可直接部署到 Docker Compose、EC2（systemd）与 Kubernetes，进程数、监听地址和执行面拆分均由配置决定，无需修改业务代码。

## 先选一条路

| 部署场景 | 操作手册 | 交付内容 |
| --- | --- | --- |
| 本机 macOS / Linux 测试部署与免容器守护 | [运维概览](../docs/OPERATIONS.md#进程守护与测试部署选型) | 单文件自部署 `install`/`uninstall`、`setup` 与 `service add/update/show/start/stop/restart/status/run` |
| 本机或单机快速拉起单实例与多实例 | [Compose](compose/README.md) | `n1`、`nginx`、`caddy`、`split`、`full-stack` 五套拓扑与一键启动命令 |
| 云主机直接运行二进制，不用容器编排 | [EC2](ec2/README.md) | systemd 单元、环境预设、NGINX/Caddy 代理与私有 VPC 安全组 |
| 挂在 CDN（CloudFront）+ 反向代理（nginx）后 | [CDN + 反向代理契约](CDN-REVERSE-PROXY-CONTRACT.md) | WebSocket 路径、Host/Origin/X-Forwarded-* 要求、`trusted_proxy`、参考 nginx 片段与 `doctor --url` 自检 |
| 部署到 Kubernetes 集群 | [Kubernetes](k8s/README.md) | Kustomize overlay、Gateway API、Traefik Ingress 与两阶段回滚 |
| 接入指标采集、告警规则与看板 | [可观测性](observability/README.md) | Prometheus 规则校验、抓取配置、Grafana 看板与告警处置步骤 |
| 将自有应用打包为生产容器镜像 | [打包自有应用](#打包自有应用) | 多阶段 Dockerfile 模板、两条最短构建路径与清单改造核对表 |

## 阅读顺序

1. 先核对本页[来源地址与限流](#来源地址与限流)与[运维端口](#运维端口)两节，避免业务端口监听非回环地址时因安全门禁拒绝启动。
2. 打开上表对应的目标环境手册，按步骤准备密钥、启动服务并验证 `/readyz` 探针。
3. 多实例上线前核对 [扩容指南](../docs/SCALING.md) 的容量放置规则，并在每次升级前对照下文[不能滚动的升级](#不能滚动的升级)。

核心概念（N、Fabric、Resident、Task）见 [术语表](../docs/GLOSSARY.md)。本目录全部参考清单均运行 `examples/full-backend` 产出的同一份产物；`split` 拓扑仅靠配置开关把公网连接与后台执行拆到不同进程组，不引入独立 API 或节点角色代码。

## 进程守护与状态观测

裸机与单机免容器部署可直接走单二进制自部署闭环：上传产物后执行 `scp ./my-app server:/tmp/ && sudo /tmp/my-app install`（非 root 账号用 `./my-app install --user`，macOS 本机直接 `./my-app install`），即可原子落地可执行文件、初始化运行目录并托管给 systemd 或 launchd。后续重跑 `install` 会把旧版二进制自动备份为 `.prev` 并平滑重启，需要回退时换回 `.prev` 再执行 `service restart`，下线清理运行 `./my-app uninstall`（保留数据目录）；无系统服务管理器时改用 `service run` 前台守护（完整选型对照见 [进程守护与测试部署选型](../docs/OPERATIONS.md#进程守护与测试部署选型)）。

自动化发布脚本可结合 `probe ready --wait` 等待新进程就绪、用 `drain --wait` 在停机前排空后台任务；在 systemd 环境中可直接通过 `systemctl status` 观察进程经 `sd_notify` 实时上报的 `Ready`、`Draining`、`Stopping` 阶段状态与 `WatchdogSec` 心跳，配合 [`ec2/kxed-liveness.sh`](ec2/kxed-liveness.sh) 补齐 `/healthz` HTTP 监听层探活。

## 不能滚动的升级

以下两类跨版本变更禁止滚动发布，必须先将旧实例全部停到 0，再整批启动新版本：

- **跨不兼容 wire 变更**：例如 Fabric Hello version 升级（见 [Fabric 传输](../crates/runtime/docs/FABRIC-TRANSPORT.md)），新旧进程无法建立 mesh session。
- **Task 执行信封格式变更**：`kxed_runtime::task::storage::ENVELOPE_FORMAT` 变化时，新旧进程虽能组网且 `/readyz` 返回 200，但旧进程无法解码新格式记录，只会在租约到期后反复释放，导致新任务在混跑期间一直等待。

新版本兼容前一个信封格式，升级前已入库的延迟任务可照常执行。跨越多个格式或回退后遗留的不可读记录，用 `task list --foreign-format` 查看，确认无对应版本进程后用 `task cancel --foreign-format --force` 清理。

本机可用 `cargo xtask upgrade-mix` 在 Docker 中验证两个 revision 的混跑行为，该命令会按两版的 `HELLO_VERSION` 与 `ENVELOPE_FORMAT` 自动验证逐台替换或整批替换；集群操作步骤见 [Kubernetes](k8s/README.md#副本数hpa-与滚动)。

## split 拓扑里的 Resident

Resident 放置候选集要求进程同时开启 `tasks.execution`。`split` 拓扑的 `public` 组关闭了 `tasks.execution`，因此三种部署环境的 public 预设均显式设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`，让 Resident 只落在 `background` 组。

若业务需要将 `#[resident]` 托管在 `public` 组，必须同时打开 `public` 组的 `tasks.execution`，否则 `config check` 预检与进程启动均会失败，键间约束见 [配置参考](../docs/CONFIGURATION.md#推导默认值与键间约束)。两项同时打开后，`public` 与 `background` 仅剩是否接收公网连接这一项区别，调整前先确认是否仍需拆分。

## N>1 preset 的共同取值

多实例（N>1）预设显式列出了以下框架默认参数，集中在一处以便按环境调整：

- **故障检测与实体迁移**：`KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL` 与 `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE` 控制判死速度；设得过快会把长停顿误判为节点离线并触发全量迁移，设得过慢则延长故障接管耗时。
- **会话退役与接管并发**：`KXED__FABRIC__SESSION__RETIRE_TIMEOUT` 限制运行期被替换 mesh session 的排空时间；托管 Resident 的进程通过 `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` 限制单次接管并发探测的前任数量，避免再平衡打满对端 credit。`residents.call_retry.*` 留在应用自身配置中。
- **进程内数据面显式声明**：组成 mesh 的清单必须设置 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，显式列出允许按实例各自保存的数据面（可选值：`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`、`reliable_push`、`ledger`、`state_machine`）。进程内 cache 与 session 在 N>1 下每实例各存一份，未列入该键却落回进程内实现时，带 seeds 或开启 `fabric.discovery.mode` 启动会直接失败；`tests/deploy/static.sh`、`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 均强制校验该项。

## 验证

修改 `deploy/` 下任何文件后，执行以下静态门禁校验（详见 [贡献指南](../CONTRIBUTING.md#部署和性能验证)）：

```bash
cargo xtask release --only compose
cargo xtask release --only deploy-static
```

`deploy-static` 默认以 `KXED_DEPLOY_DOCKER=1` 运行；本机未安装 `promtool`、`kubeconform`、`systemd-analyze`、Caddy 或 NGINX 时，会自动拉取 `.env` 中 `KXED_SERVICES_REGISTRY` 下按 digest 固定的容器执行校验。改动部署拓扑时，再运行 `cargo xtask verify-all --only deploy --allow-dirty` 完成镜像构建与全拓扑冒烟，分步脚本见 [部署验证](../tests/deploy/README.md)。

在仓库根目录构建带提交号与版本标记的 `full-backend` 镜像（`kxed_build_info` 指标与镜像 LABEL 均读取这两个构建参数）：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
```

在本机用单容器启动并验证就绪探针：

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
curl --fail http://127.0.0.1:9090/readyz
docker stop kxed-full-backend
```

单容器运行要点：

- **必填密钥**：镜像默认设 `KXED_ENV=production` 且 `.dockerignore` 排除了 local overlay，必须注入 `KXED__AUTH__JWT__SECRET` 与 `KXED__APP__KEY`；本地签发测试 token 可执行 `cargo xtask full-backend-token --jwt-key-file <保存同一密钥的文件>`。
- **端口与存储**：业务端口监听 `0.0.0.0`，`/healthz`、`/readyz` 与 `/metrics` 仅在运维端口 `9090` 应答；Fabric 保持回环监听（`seeds` 为空且未开启 `fabric.discovery.mode`），命名卷持久化默认 SQLite Task 库。
- **生产镜像引用**：`:local` 标签仅限本机测试，生产清单必须固定为镜像仓库返回的 `@sha256:` digest；共享存储与私网组建方式见 [EC2](ec2/README.md) 与 [Kubernetes](k8s/README.md)。

执行单容器全协议与优雅退出冒烟测试：

```bash
tests/deploy/container-smoke.sh
```

## 数据层运维

### 备份范围

| 数据 | 位置 | 备份 | 丢失的后果 |
| --- | --- | --- | --- |
| Task、Cron 与 MapReduce 状态（SQL） | `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children`（按 `namespace` 列隔离） | 必须 | 已接纳未完成的任务、调度计划与图状态全部丢失 |
| Task、Cron 与 MapReduce 状态（Redis 或 Valkey） | `kxed:task:{<namespace>}:` 前缀的全部 key（含 `:format` 标记） | 必须，用实例 RDB 或 AOF | 同上；仅恢复部分 key 缺少 `:format` 时按 `CorruptRecord` 拒绝启动 |
| Search 同步 | 业务库 `kxed_search_outbox`、`kxed_search_dead_letter`、`kxed_search_import_progress` | 必须，与业务表同时间点 | 未同步变更与死信丢失，需全量重建索引 |
| 认证记录（SQL AuthStore，含 `AuthPlugin::with_database`、`FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`） | `kxed_auth_records`、`kxed_auth_subjects` | 必须 | 已签发的可撤销 token 与会话全部失效，用户需重登 |
| SQL session（`session.backend = "database"`、`SessionPlugin::sql`、`FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`） | 业务库 `kxed_session_records` | 不需要 | 用户重新登录 |
| Fly 账户（`SeaOrmAccountService`） | 迁移 `m20261011_000001_fly_account_tables` 创建的 `fly_users`、`fly_tenants`、`fly_memberships`、`fly_login_limits`、`fly_recovery_codes` | 必须，与认证记录同时间点 | 账户、租户成员、TOTP 与恢复码丢失，无法登录 |
| Fly 账户（应用自实现 `AccountService`） | 应用自有表 | 由应用决定 | 由应用决定 |
| 认证账户（`AuthPlugin::with_accounts`） | 业务库 `kxed_users`、`kxed_user_recovery_codes` | 必须，与认证记录同时间点 | 账户与凭证丢失；时间点不一致会导致安全戳失配、已发 token 失效 |
| 站内信与推送（`NotifyPlugin`） | 业务库 `kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter` | 必须，与业务表同时间点 | 站内信及未投递推送、死信丢失 |
| SQLite 文件（默认 `kxed-tasks.sqlite` 或 `sqlite:` 业务库） | 工作目录 `.sqlite` 及 `-wal`、`-shm`（容器内为 `/var/lib/kxed` 卷） | 必须，在线执行 `.backup` 或 `VACUUM INTO` | 直接复制主文件会丢失 `-wal` 中已提交数据甚至损坏快照 |
| 业务数据 | 应用业务库 | 由应用决定 | 由应用决定 |
| Redis 上的 HTTP session 与 cache | `SessionPlugin`、`CachePlugin` 的 Redis key | 不需要 | 用户重新登录，缓存冷启动 |

SQLite 在线一致快照命令（在宿主机上对本地磁盘卷文件执行，无需停机且不阻塞写入）：

```bash
sqlite3 kxed-tasks.sqlite ".backup /backup/kxed-tasks-$(date +%Y%m%d%H%M%S).sqlite"
sqlite3 kxed-tasks.sqlite "VACUUM INTO '/backup/kxed-tasks-$(date +%Y%m%d%H%M%S).sqlite'"
```

- **命令选型**：两条命令均生成不含 `-wal`/`-shm` 的单文件快照；`.backup` 按页复制最快，高并发写入频繁打断复制时改用单读事务完成的 `VACUUM INTO`（目标路径须不存在，同时整理空闲页）。
- **执行环境与恢复**：运行镜像不含 `sqlite3`，须在宿主机本地文件系统执行，严禁对网络文件系统上的 WAL 库执行；恢复前必须停掉全部进程并删除原目录残留的 `-wal` 与 `-shm`。

Task 存储表结构与格式标记合同见 [Task 存储合同](../crates/runtime/docs/STORAGE.md) 与 [Redis Task 存储](../crates/runtime/docs/REDIS.md)。

### 恢复

1. **全量停机**：将全部 kxed 实例缩到 0（Kubernetes 将全部 Deployment 缩至 0 并等 Pod 退出，EC2 在所有机器执行 `systemctl stop kxed`），防止存活进程继续推进租约覆盖刚恢复的数据。
2. **对齐时间点恢复**：将 Task 存储、业务库与 Search 同步表恢复到同一时间点快照，避免业务事务与关联任务只恢复其中一侧。
3. **原命名空间启动**：保持原有的 `tasks.storage.namespace` 启动服务，不同 namespace 看不到已恢复记录。

恢复后的预期运行行为：

- **Task 至少一次重跑**：快照时刻后执行完的任务回到未完成状态，租约到期后重新执行，业务 handler 须保证幂等。
- **Cron 积压处理**：持久计划按各自策略补跑，默认 `CronMisfire::Latest` 只补最近一次，`CatchUp` 每轮至多补 `TaskSettings::cron_catch_up_limit`（32 个），`Skip` 跳过超出 `tasks.cron.misfire_grace` 的积压，见 [Cron 停机积压与重叠](../docs/guide/11-cron.md#停机积压与重叠)。
- **Resident 按需重建**：下次调用时经 `activate` 从恢复后的业务存储加载状态，落盘继续受存储 fence 条件写保护。

### 回退到上一版 binary

```mermaid
flowchart LR
    sig["收到停机信号 / 开始回退"] --> unready["/readyz 转 503 (draining) 摘除公网流量"]
    unready --> drain["等待 drain_delay 并在 30s 窗口内排空在途请求与插件"]
    drain --> switch["两阶段安全回退 (stage-app 就绪 -> 切流 -> 删旧负载) 或整批切换"]
```

执行版本回退前，先逐项核对新版本是否引入了旧 binary 不兼容的存储记录或通信帧：

| 新版本变更项 | 旧 binary 的表现 | 回退前置动作 |
| --- | --- | --- |
| Task SQL 记录 `format_version` 变化 | 探针与领取遇到未知 `format_version` 返回 `CorruptRecord`，启动失败 | 禁止直接回退；先等新版本跑完存量记录并过保留期，或从升级前备份恢复 |
| Task SQL 表结构新增列或新终态 | 按 [Task 存储合同](../crates/runtime/docs/STORAGE.md) 的降级与回退规则表现 | 按该合同章节要求执行清理或恢复 |
| Durable 帧版本升级 | 高版本兼容低版本帧（如 v3 读 v1/v2），低版本无法解码高版本写出的帧 | 同 `format_version` 变化 |
| Fabric Hello version 变化 | 新旧进程建不成 mesh session | 整批替换：全部停机后再启动上一版本，禁止滚动回退 |
| Task 执行信封格式（`ENVELOPE_FORMAT`）变化 | 可组网就绪，但低版本领到新格式记录不执行，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}` | 整批替换；先排空在途任务，残留项用 `task list --foreign-format` 与 `task cancel --foreign-format --force` 清理 |
| dispatch、Task、Event 或 Resident 改字段类型或加枚举变体 | 对端解码失败（触发 `KxedFabricWireShapeMismatch`）；仅增 `#[serde(default)]` 字段或删字段可互通 | 整批替换，见 [SPEC 第 7.10 节](../docs/SPEC.md#710-载荷编码与兼容) |
| 框架信封布局变化（如 `AppErr` 增减元素） | 旧调新回 502 `dispatch_reply_undecodable`，新调旧静默丢弃多出字段 | 整批替换；带 wire golden 的内部帧变化会同步抬升 `HELLO_VERSION` |
| 新版本增删或修改了 `App::cron` | 上一版构建代次更低，不覆盖或取消新版声明的计划 | 保留新计划可直接回退；需恢复旧声明时设 `KXED__TASKS__CRON__GENERATION` 为当前 `date +%s` |

回退执行与补充约束：

- **滚动与整批判定**：除上表最后一行外均不涉及时可直接滚动回退；只要 `HELLO_VERSION` 或 `ENVELOPE_FORMAT` 任一变化，一律整批替换（更早历史版本累计 5 次读到未知信封会结算为 `Failed`，见 [Task 存储合同](../crates/runtime/docs/STORAGE.md)）。
- **内部帧 wire golden**：`AppErr`、`Uid`、Resident/Event/Presence/Task/Cron/dispatch 内部帧及 `TaskIdentity` 均受 wire golden 保护，布局变化必抬升 `HELLO_VERSION`（见 [FABRIC-TRANSPORT.md](../crates/runtime/docs/FABRIC-TRANSPORT.md#wire-golden)）。
- **Cron 代次覆盖**：若构建设了固定 `SOURCE_DATE_EPOCH` 或回退时覆盖了 `KXED__TASKS__CRON__GENERATION`，下次正常发版前必须移除该环境变量并发布新产物，见 [TASK 第 5 节](../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)。
- **EC2 回退命令**：将 `/opt/kxed/bin/kxed-example-full-backend` 软链指回上一版 `/opt/kxed/releases/<revision>/` 二进制，同步覆盖 `/etc/kxed/kxed.sha256` 后执行 `systemctl restart kxed`，详见 [EC2 安装应用](ec2/README.md#安装应用)。
- **Kubernetes 回退命令**：用上一版镜像 `@sha256:` digest 重新 apply overlay，或执行 `kubectl -n kxed rollout undo deployment/<name>`；需整批替换时先缩至 0，详见 [Kubernetes](k8s/README.md#副本数hpa-与滚动)。
- **安全红线**：运维端口仅走私网；`fabric.psk` 与 `fabric.psk_accept` 严禁以明文写入任何 `deploy/` 清单，只能经挂载配置或 Secret 注入。

## 来源地址与限流

注册了 `SecurityPlugin` 且业务端口绑定在非回环地址时，必须显式配置 `KXED__SECURITY__TRUSTED_PROXY__POLICY`（保持默认 `unset` 会拒绝启动）。通用模板（`compose/n1/compose.yaml`、`k8s/template` 与 [Dockerfile 模板](#打包自有应用)）不预置此键，接入了 `SecurityPlugin` 的应用按下表在 override 或 component 中配置：

| 部署拓扑 | 策略取值 | 适用依据 |
| --- | --- | --- |
| Compose `nginx`、`caddy`、`full-stack`；EC2 NGINX/Caddy 预设 | `forwarded_headers` | 同机反向代理覆盖或追加真实对端地址到 `X-Forwarded-For` 末尾，按客户端独立限流 |
| Kubernetes `forwarded-headers` overlay（Ingress 与 Gateway API） | `forwarded_headers` | 入口控制器追加客户端 IP（前置 L4 LB 须保留源 IP，入口 namespace 须打 `kxed.io/http-ingress=true` 标签，见 [Kubernetes 部署](k8s/README.md#选择一个最终-overlay)） |
| Compose `n1`、`split` 直连；Kubernetes `app`、`split` 直连 overlay | `peer` | 无可信前置代理，忽略客户端可伪造的转发头（计入 `kxed_security_forwarded_header_ignore_total`） |

若 EC2 代理前还有一层 ALB，须在代理侧配置信任 ALB 网段还原真实 IP；若在代理后仍配 `peer`，`security.rate_limit`（默认 100 rps、burst 200）将变成全进程共享总额度，需按 `server.http.max_in_flight` 同步放大。

业务 TCP 始终按连接对端统计 `max_per_source`（默认 256），WebSocket、SSE 与流式 gRPC 仅在 `forwarded_headers` 下按还原后的 `ClientIp` 统计。凡经代理转发且按连接对端计数的流量，必须将代理网段加入 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES`，改由代理侧执行单客户端并发上限：

| 部署拓扑 | `EXEMPT_SOURCES` 豁免网段 | 单客户端连接数限制位置 |
| --- | --- | --- |
| Compose `nginx`、`full-stack` | 固定网段 `172.31.1.0/24`、`172.31.3.0/24`（冲突时设 `KXED_COMPOSE_SUBNET`） | `nginx.conf` 在 HTTP 与 stream 各设 `limit_conn` 256（IPv6 按完整地址计，不按 /64 聚合） |
| Compose `caddy` | 固定网段 `172.31.2.0/24` | 标准 Caddy 无按源 IP 连接数上限，需要时换 NGINX 或在前置 LB 限制 |
| EC2 NGINX、Caddy 预设 | 走 `127.0.0.0/8` 默认豁免，无需额外配置 | NGINX `limit_conn` 限 256；Caddy 直连 TCP 仍由应用按客户端 IP 限 `max_per_source` |
| Kubernetes `forwarded-headers` overlay | 默认写 kind Pod 网段 `10.244.0.0/16`，生产必须改为集群真实 Pod 网段（`hostNetwork` 改节点网段） | Traefik `Middleware/kxed-client-limit` 限 `inFlightReq` 256；Envoy Gateway 仅限 listener 总连接数 |

## 响应压缩

Compose 与 EC2 的 Caddy 配置仅压缩 CSS、JavaScript、纯文本、JSON、XML、WASM 与 SVG，不压缩 `text/html`，防止同页包含用户输入与会话/CSRF 令牌时经压缩长度泄露敏感内容（BREACH），详见 [`SECURITY.md`](../SECURITY.md)。NGINX 拓扑与 Kubernetes overlay 默认不开启响应压缩。

## 运维端口

```mermaid
flowchart LR
    client["公网客户端"] -- "HTTP / WS / TCP / UDP" --> edge["反向代理 / Ingress / Gateway"]
    edge -- "业务请求 -> 8080 / 9443 / 9444" --> pub["公网业务端口 (对探针与指标回 404)"]
    edge -- "仅转发 /readyz 供 LB 摘流" --> mgmt["内网运维端口 9090 (/healthz · /readyz · /metrics · /stat)"]
    prom["内网 Prometheus / Kubelet / systemd"] -- "私网或回环抓取与存活探测" --> mgmt
```

开启公网连接的进程（`server.public.enabled = true`）将 HTTP 或独立 WebSocket 绑定到非回环地址（如 `0.0.0.0`、`::`）时，必须同时满足以下四项条件，缺一即拒绝启动：

- **CSRF 与 Origin 防护**：已注册 `SecurityPlugin`，或显式设置 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`（仅适用于无 cookie 会话或已在 `SessionPlugin` 校验同步器令牌的应用，网关层不代做 CSRF/Origin 校验）。
- **独立运维端口**：已设置 `KXED__SERVER__MANAGEMENT__BIND`（镜像默认 `0.0.0.0:9090`）。`/healthz`、`/readyz`、`/metrics` 与 `/stat` 仅在该端口应答，业务端口一律返回 404，暴露范围见 [`SECURITY.md`](../SECURITY.md)。
- **可信代理策略**：注册了 `SecurityPlugin` 时，`KXED__SECURITY__TRUSTED_PROXY__POLICY` 不能为默认 `unset`，按[来源地址与限流](#来源地址与限流)取值。
- **非本地环境**：已显式设置 `KXED_ENV`（参考清单与模板均设 `KXED_ENV=production`），避免回落到默认 `local` 环境加载关闭 `Secure` cookie 的本地配置。

关闭公网连接的 `background` 进程（`KXED__SERVER__PUBLIC__ENABLED=false`）豁免上述门禁，并在参考清单中将 `KXED__SERVER__HTTP__BIND` 绑在 `127.0.0.1:8080`（见 [`SECURITY.md`](../SECURITY.md#http-与-websocket-默认防线)）。入口代理仅把公网 `/readyz` 转发至 `9090` 供外部负载均衡摘流，绝不转发 `/healthz` 与 `/metrics`。

## 执行运维命令

通过 binary 子命令执行死信查看、数据库迁移或节点状态查询（见 [运维命令](../docs/guide/04-commands.md)）时，必须复用服务进程的环境变量、工作目录与运行用户，避免直接裸跑 binary 误读缺省配置：

```bash
# Compose：进入运行中的 app 容器执行
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend task dead list
# Kubernetes：进入运行中的 Pod 执行
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend task dead list
# EC2：经包装脚本继承 systemd 单元的用户、目录、环境与沙箱属性
sudo /opt/kxed/bin/kxed-command.sh task dead list
# 无运行中容器时启动一次性容器，挂载与环境变量同服务容器
docker run --rm --env-file my-app.env my-app:local task list
```

发布期间开启与关闭全局维护模式（状态写入共享 Task 存储或 `database.url` 控制表，任一实例执行一次即全集群生效，`/readyz` 保持 200 不触发摘流，详见 [内建命令](../docs/guide/04-commands.md#内建命令)）：

```bash
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --retry 60 --secret
sudo /opt/kxed/bin/kxed-command.sh down --force --retry 60 --secret
# 通过 stdin 传入自定义放行口令，避免进入进程参数（kubectl 须加 -i）
kubectl -n kxed exec -i "$pod_name" -- /usr/local/bin/kxed-example-full-backend down --force --secret-stdin < maintenance-secret.txt
# 维护结束恢复放行
sudo /opt/kxed/bin/kxed-command.sh up
```

入口分流与执行规则：

- **预检分流**：`docker compose exec` 与 `kubectl exec` 绕过 `ENTRYPOINT`；`docker run` 经过 `ENTRYPOINT`，无子命令或子命令为 `serve` 时先执行 `config check` 再启动服务（服务模式带 `--json` 或 `--color` 直接以 64 退出）。
- **命令模式**：传入具体运维子命令时不跑预检，stdout 仅输出命令结果以便管道接 `jq`；命令进程连接存储但不领任务、不入 mesh，非交互终端执行破坏性命令须加 `--force`。详见 [Compose](compose/README.md#执行运维命令)、[Kubernetes](k8s/README.md#执行运维命令) 与 [EC2](ec2/README.md#执行运维命令)。

## 密钥生成

所有部署密钥均可直接用 `openssl` 生成，同一执行面的全部实例必须共用同一份密钥，并存入 secret manager、Kubernetes Secret 或受限权限的 production overlay 文件：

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

## 进程内 TLS

除在 NGINX、Caddy、Ingress 或云负载均衡器终止 TLS 外，也可由应用进程直接终止 TLS：

1. **开启编译特性**：构建镜像时为 facade 启用 `tls`（aws-lc-rs）或 `tls-ring`（ring）feature；未编入时开启 `server.tls.enabled = true` 会拒绝启动（`full-backend` 默认未编入）。
2. **配置证书路径**：设置 `KXED__SERVER__TLS__ENABLED=true`、`KXED__SERVER__TLS__CERT_PATH` 与 `KXED__SERVER__TLS__KEY_PATH`（默认覆盖 HTTP 与独立 WebSocket，业务 TCP 需另设 `KXED__SERVER__TLS__LISTENERS__TCP=true`）。
3. **只读整卷挂载与热更新**：Kubernetes 使用 `kubernetes.io/tls` Secret 整卷挂载（禁用 `subPath`，否则 kubelet 不更新文件）；进程按 `server.tls.reload_interval`（默认 `30s`）轮询热加载新证书，`config check` 启动前同步校验公私钥配对。
4. **保持探针明文**：运维端口（`server.management.bind`）固定为明文 HTTP/1，健康探针与 Prometheus 抓取继续使用 `http://`。
5. **配置前置网关透传**：前置 Ingress 或 Gateway 改为 TLS passthrough 或后端重加密，详见 [配置参考](../docs/CONFIGURATION.md)。

## OpenTelemetry 导出

启用进程内 OTLP 直推的步骤如下：

1. **开启编译特性**：构建镜像时为 facade 启用 `otel` feature，未编入时设置 `telemetry.otlp.enabled = true` 会启动失败。
2. **配置导出端点与凭据**：设置 `KXED__TELEMETRY__SERVICE_NAME`、`KXED__TELEMETRY__OTLP__ENABLED=true` 与 `KXED__TELEMETRY__OTLP__ENDPOINT`（默认 `http://127.0.0.1:4318`）；认证头 `telemetry.otlp.headers` 写入受保护配置文件或 Secret。
3. **核对导出信号**：进程通过 OTLP 自动推送全链路 traces（跨 Event、Resident、Task 传播上下文）、`http.server.request.duration`、`http.server.active_requests` 及 `/metrics` 全部指标（`telemetry.logs.enabled = true` 时含 `/v1/logs` 日志），Collector 无需再配 prometheus receiver 抓取。
4. **放行集群出站**：Kubernetes 部署时在 overlay 的 `kxed-egress` NetworkPolicy 中放行 Collector 端口，完整配置见 [配置参考](../docs/CONFIGURATION.md)。

## 打包自有应用

将 [`template/Dockerfile`](template/Dockerfile) 与 [`template/.dockerignore`](template/.dockerignore) 复制到自有应用仓库根目录，确保仓库已提交 `Cargo.lock` 并建有 `config/` 目录（可仅含 `.gitkeep`），再按是否注册 `SecurityPlugin` 选择下列路径。

### 最短路径：不注册 SecurityPlugin

适用于无 cookie 会话或已自行实现 CSRF 防护的应用（同 [README 快速开始](../README.md#快速开始) 默认组合）：

1. 将 `Dockerfile` 中的 `my-app` 全局替换为自有 binary 名称。
2. 构建镜像：

   ```bash
   docker build --build-arg KXED_REVISION="$(git rev-parse HEAD)" -t my-app:local .
   ```

3. 显式放行无 `SecurityPlugin` 门禁并启动容器：

   ```bash
   docker run --detach --name my-app -p 8080:8080 \
     -e KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true my-app:local
   ```

4. 在容器内验证运维端口 `9090` 就绪状态：

   ```bash
   docker exec my-app curl --fail --silent http://127.0.0.1:9090/readyz
   ```

### 最短路径：注册了 SecurityPlugin

1. 替换 `Dockerfile` 中的 `my-app` 后，将构建期预检行的前缀改为来源地址策略：

   ```dockerfile
   RUN KXED__SECURITY__TRUSTED_PROXY__POLICY=peer /usr/local/bin/my-app config check
   ```

2. 按上一节相同命令执行 `docker build`。
3. 启动容器并按实际拓扑传入来源地址策略（直连用 `peer`，经可信代理转发用 `forwarded_headers`）：

   ```bash
   docker run --detach --name my-app -p 8080:8080 \
     -e KXED__SECURITY__TRUSTED_PROXY__POLICY=peer my-app:local
   ```

4. 执行 `docker exec my-app curl --fail --silent http://127.0.0.1:9090/readyz` 确认返回 200。

### 同源托管 Vite SPA 产物

前后端同源部署时，为应用启用 `static-files` 特性，并在 [`template/Dockerfile`](template/Dockerfile) 中取消可选 Node 构建阶段与运行期复制的注释：

```dockerfile
FROM node:22-bookworm-slim AS web
WORKDIR /app/web
COPY web/package*.json ./
RUN npm ci
COPY web ./
RUN npm run build
```

在运行阶段将产物复制到 `/srv/web` 并设置 `KXED__STATIC_FILES__SPA__DIR=/srv/web`：

```dockerfile
COPY --from=web /app/web/dist /srv/web
ENV KXED__STATIC_FILES__SPA__DIR=/srv/web
```

- **构建期预检覆盖产物**：在 `USER 10001:10001` 下执行的 `config check` 会同时校验 `/srv/web` 目录与 `static_files.spa.index`（默认 `index.html`）存在且非 root 可读；若与自定义 `fallback` 冲突也会直接失败。
- **缓存、CSP 与探针边界**：`static_files.spa` 默认对 `/assets/*` 返回 `public, max-age=31536000, immutable`，对其余文件返回 `no-cache` 加 blake3 内容哈希 ETag，并写入不含 `unsafe-inline` 的默认 SPA CSP（不放宽 API 全局 `default-src 'none'`）；`/healthz`、`/readyz` 与 `/metrics` 不受回退影响。
- **多实例与路径限制**：前端 `base` 必须保持为 `/`；将 `dist` 直接打进镜像可保证 N>1 各副本内容一致且内容哈希 ETag 不抖动，滚动发布期间可通过保留上一版 `assets/` 或配合独立 CDN 缓解旧页签资源 `404`，完整接入见 [前后端分离与 Vite 集成](../docs/guide/31-frontend-vite.md)。

迁移至 Compose、Kubernetes 或 EC2 前，请按[改造清单](#改造清单)逐项修改；以下小节列出排障所需的底层约束。

### 模板与通用清单的范围

- **无插件通用基座**：`compose/n1/compose.yaml` 与 `k8s/template` 仅包含 HTTP、运维端口、Task 存储与 Fabric 等核心框架配置，不含任何插件键；`full-backend` 专属配置通过 `compose/n1/full-backend.yaml` 与 `k8s/full-backend` 叠加。
- **构建上下文隔离**：[`template/.dockerignore`](template/.dockerignore) 排除 `target/`、`.git`、`.env*`、本地 SQLite 文件及 `config/environments/local`，必须放在 build context 根目录才生效。
- **统一目录与缓存**：镜像内配置目录 `/etc/kxed` 与数据目录 `/var/lib/kxed` 与通用清单对齐；Rust 构建缓存挂载遵循 [Docker Rust 指南](https://docs.docker.com/guides/rust/) 与 [缓存优化指南](https://docs.docker.com/build/cache/optimize/)。

### 放行键与预检行的前缀

- **默认拦截裸跑**：镜像不预置 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY`；模板仅在构建期单条 `RUN ... config check` 上临时放行，无 `SecurityPlugin` 的应用运行时必须在部署清单中显式注入该变量（详见 [`SECURITY.md`](../SECURITY.md) 与 [认证应用责任](../crates/plugins/docs/AUTH.md#应用责任)）。
- **预检前缀匹配**：注册了 `SecurityPlugin` 却未改预检前缀时，构建期报 `security.trusted_proxy.policy is unset`；反之未编入 `security` 却写了该前缀时报 `have no ConfigSection`，编入但未注册时报 `this App does not register`。
- **模板自动化验证**：`cargo xtask release --only deploy-template` 会自动按上述两条路径分别构建并验证 `9090` 端口 `/readyz`。

### 构建参数、数据目录与依赖锁

- **注入提交版本号**：构建时务必传入 `--build-arg KXED_REVISION="$(git rev-parse HEAD)"`，供 `kxed_build_info` 指标与 `KxedBuildRevisionMismatch` 告警识别多版本并存。
- **数据目录属主**：镜像内预建归属 `10001:10001` 的 `WORKDIR /var/lib/kxed`，使首次挂载空命名卷时自动继承非 root 写权限；若修改路径，须与改造清单同步。
- **锁文件固定依赖**：必须提交 `Cargo.lock` 以通过容器镜像构建中的 `--locked` 校验。
- **配置与密钥分离**：`COPY config` 仅打包基础配置；生产密钥、数据库 URL 与 Fabric PSK 律经运行期环境变量或 production overlay 注入。

### 来源地址策略不进镜像

- **按环境拓扑注入**：`KXED__SECURITY__TRUSTED_PROXY__POLICY` 绝不写进镜像或基础 `config/security.toml`，直连与代理拓扑在部署清单中按[来源地址与限流](#来源地址与限流)分别设置，漏写时启动即失败。
- **本地开发配置隔离**：本机开发所需的 `peer` 写在 `config/environments/local/security.toml`，由 `.dockerignore` 自动排除在镜像之外（参考 `examples/full-backend` 与 [Fly 教程](../crates/livecell/docs/FLY-GUIDE.md)）。

### 环境与配置目录

- **生产 overlay 目录存在性**：`KXED_ENV=production` 要求存在 `/etc/kxed/environments/production/` 目录或 `.env.production` 文件，两者皆无时加载配置报 `config environment "production" selected but ... does not exist`；模板通过 `install -d` 自动兜底创建空目录（规则见 [配置参考](../docs/CONFIGURATION.md)）。
- **裸机 systemd 必设环境名**：直接拷贝二进制与 `config/` 到主机运行时同样必须设置 `KXED_ENV=production`，否则回落到缺省 `local` 环境会导致公开监听或 release 构建拒绝启动。

### 构建期预检与启动时预检

- **非 root 构建期预检**：模板在切换 `USER 10001:10001` 后执行 `my-app config check`，确保静态资源、`livecell.assets.*`、`i18n.dir` 及进程内 TLS 证书的读取权限与运行期一致（详见 [配置预检](../docs/CONFIGURATION.md#配置预检)）。
- **插件附加预检项**：注册 `SeaOrmPlugin`、`ObjectStorePlugin::new()` 或开启 `with_object_store_uploads()` 的 `LivecellPlugin` 时，预检会校验 `database.url`、`object_store.s3.bucket` 与 `livecell.uploads.token_key`（例外项见 [不在预检范围的项](../docs/CONFIGURATION.md#不在预检范围的项)）。
- **运行期注入改启动前预检**：若必填项（如 `database.url`、`app.key`、运行时挂载证书）仅在部署期注入，须删去 Dockerfile 中的 `RUN ... config check`，改用 [`entrypoint.sh`](../examples/full-backend/entrypoint.sh) 或 systemd `ExecStart` 在启动服务前执行预检（见 [EC2 存活探测](ec2/README.md#存活探测与自动重启)）。

### 改造清单

复用 Compose 与 Kubernetes 通用模板时，逐行核对下表（只追加配置，不删减基座安全项）：

| 核对项 | Compose（`compose/n1/compose.yaml`） | Kubernetes（`k8s/template`） |
| --- | --- | --- |
| image | 启动前设置 `KXED_IMAGE` | 在 overlay 用 `kustomize edit set image kxed-app=<registry>/<name>@sha256:<digest>` 替换占位 `kxed-app:local` |
| selector 标签 | 不涉及 | 单应用可保留 `kxed-app`；同 namespace 多应用时在 `labels` 设 `includeSelectors: true` 改为独立应用名 |
| 名字与命名空间 | `docker compose --project-name my-app` | 修改 `namespace`、`namePrefix`，同步更新 `KXED__FABRIC__SEEDS`、`KXED__TASKS__STORAGE__NAMESPACE` 与 `KXED__FABRIC__CLUSTER__ID` |
| 配置目录 | 沿用模板 `/etc/kxed` 与 `environments/production/` | `kxed-resources` Secret 挂至 `/etc/kxed/environments/production`（仅放入实际用到的插件配置文件） |
| 数据目录与 Task 存储 | 命名卷挂 `/var/lib/kxed`（默认 SQLite），共享库在 override 覆盖 `KXED__TASKS__STORAGE__URL` | 从 `kxed-task-storage` Secret 的 `url` 读取全副本共享数据库地址 |
| 进程内数据面 | 单实例无 seeds 且未开 `discovery.mode`，无需改动 | 模板为 3 副本且仅声明 `cache`；注册 `SecurityPlugin` 或 `SessionPlugin` 时必须按下文二选一配置，否则 CrashLoop |
| `security.trusted_proxy.policy` | 注册 `SecurityPlugin` 时在 override 必填 `peer` 或 `forwarded_headers` | 注册 `SecurityPlugin` 时在自有 component 必填 `peer` 或 `forwarded_headers` |
| 不注册 SecurityPlugin | 无 cookie 会话应用在 override 显式设 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY: "true"` | 同条件应用在自有 component 追加 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` |
| 自有必填项与具名监听 | 在 override 追加 `environment` 与 `ports`（参考 `compose/n1/full-backend.yaml`） | 在 component 追加 env、`containerPort`、Service 及整条 `kxed-ingress` 规则（参考 `k8s/full-backend`） |

Kubernetes 多副本「进程内数据面」二选一配置（切忌写入未编入 feature 的配置段，否则预检报 `config namespaces have no ConfigSection`）：

- **共享 Redis/数据库后端（推荐）**：启用 `cluster-backends`（或对应 `*-redis` feature），注册 `RedisPlugin` 并在 `kxed-resources` 的 `redis.toml` 填入 `url`，设置 `KXED__SESSION__BACKEND=redis`、`KXED__CACHE__BACKEND=redis`、`KXED__SECURITY__RATE_LIMIT__BACKEND=redis`（会话也可用 `SeaOrmPlugin` 设 `session.backend = "database"`）。
- **显式承认进程内分裂**：在 component 中将 `KXED__FABRIC__ALLOW_PROCESS_LOCAL` 改为 `cache,rate_limit`（含会话再加 `session`），代价见 [N>1 preset 的共同取值](#n1-preset-的共同取值)，且会触发 `KxedSecurityRateLimitProcessLocal` 告警。

各环境叠加写法与 EC2 裁剪要点：

- **Compose 叠加运行**：执行 `docker compose --project-name my-app -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml up`。
- **Kubernetes overlay 示例**：引用 `k8s/template` 并同步替换选择器、mesh DNS 与集群标识（新增 TCP/UDP 入站规则时用 JSON patch `op: add` 追加完整规则，切勿把已有规则 `ports` 删空以免放行全端口）：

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

- **EC2 预设与脚本裁剪**：复制 preset 后删去不需要的 `LISTENERS__MAIN__BIND`（同步删代理 9443/9444 转发），修改 `KXED__FABRIC__CLUSTER__ID` 与 `tasks.toml` 的 `namespace`，未注册 `SecurityPlugin` 时删去 `KXED__SECURITY__TRUSTED_PROXY__POLICY`；同步替换 `kxed.service` 与 `kxed-command.sh` 中的 binary 路径并保持沙箱 `--property` 一致。

在自有应用仓库执行上线前静态与预检验证（无需 kxed 仓库的 `xtask`）：

```bash
# Compose：校验合并后的语法与变量插值
docker compose -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml config --quiet
# Kubernetes：渲染 overlay 并按严格 schema 校验
kubectl kustomize deploy/my-app | kubeconform -strict -summary -
# EC2：校验 systemd 单元，并用包装脚本在同等沙箱与用户下跑配置预检
systemd-analyze verify /etc/systemd/system/my-app.service
sudo /opt/my-app/bin/kxed-command.sh config check
# 通用容器预检：注入生产同名环境变量验证返回码为 0
docker run --rm --env-file my-app.env my-app:local config check
```

## Livecell 多进程

Livecell 应用以 N>1 部署前，逐项核对以下硬性条件（合同见 [LIVECELL.md 第 8 节](../crates/livecell/docs/LIVECELL.md#8-多进程与部署)，完整两进程示例见 [examples/livecell-cluster](../examples/livecell-cluster/README.md)）：

- **连接 Fabric 集群**：配置 `fabric.psk` 并开启 `fabric.discovery.mode`（或设置 `fabric.seeds`），支撑跨节点页面状态透明转发（见 [8.2 节](../crates/livecell/docs/LIVECELL.md#82-跨节点透明代理与集群扇出)）。
- **共享会话与认证存储**：设置 `session.backend = "redis"` 或 `"database"`，认证记录使用 `AuthPlugin::new().with_database(accounts)` 或 `FlyAccountPlugin::seaorm(base, home)` 存入共享库（见 [AUTH.md](../crates/plugins/docs/AUTH.md)）。
- **统一上传与静态资产**：`UploadHandler` 写入共享存储并声明 `UploadLocality::Shared`；各实例 `livecell.assets.local_dir` 保持一致，或经 `livecell.assets.publish_dir` 与 `livecell.assets.base_url` 发布到共享位置（见 [8.4 节](../crates/livecell/docs/LIVECELL.md#84-部署硬约束)）。
- **网关透传升级**：负载均衡器无需开启会话粘性，但必须透传 WebSocket upgrade。
- **客户端真实 IP**：Livecell 转发准入与 Fly 登录限流复用 `SecurityPlugin` 按 `security.trusted_proxy` 还原的地址；未注册 `SecurityPlugin` 时只能取连接对端（见 [`SECURITY.md`](../SECURITY.md)）。

## 内存分配器

Linux glibc malloc 默认按线程创建多个内存池（arena），Tokio 任务跨线程迁移时易滞留空闲块导致 RSS 虚高（8 核机器压测 64 MiB Event 预算可涨至约 400 MiB，设 `MALLOC_ARENA_MAX=2` 后稳定在约 145 MiB 且吞吐不变）。

本目录所有参考镜像与 EC2 `kxed.service` 均默认设置 `MALLOC_ARENA_MAX=2`，避免碎片触发容器 `limits.memory`（公式见 [Kubernetes 内存上限](k8s/README.md#内存上限)）或 `MemoryMax=512M` OOM。自建镜像与 systemd 单元应保留该环境变量；改用 jemalloc 或 mimalloc 时按各自分配器参数调优。

## 内核参数

SQL Task 存储通过 sqlx 连接 PostgreSQL 或 MySQL，默认不开启 TCP keepalive 与 `TCP_USER_TIMEOUT`。当数据库主机静默断网且不回 RST 时，在途请求需等待 Linux `net.ipv4.tcp_retries2`（默认 15，约 15 分钟）重传耗尽才报错；建议在宿主机 `/etc/sysctl.d/` 或 Pod `securityContext.sysctls` 中将其调低至 `8`（约 100 秒）。

若请求已被对端确认但响应丢失，框架自建连接池对调用方超时放弃后的连接最多等待 `tasks.storage.connect_timeout`（默认 5s），归还检查超时后直接关闭连接释放名额（外部注入连接池无此截断）。Redis 与 Valkey 客户端内置心跳与 `TCP_USER_TIMEOUT`，不受该内核参数影响，见 [Redis Task 存储](../crates/runtime/docs/REDIS.md) 与 [Redis plugin](../crates/plugins/docs/REDIS.md)。
