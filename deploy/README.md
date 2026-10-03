# deploy

本目录提供部署配置与可观测性资产。Compose、EC2 和 Kubernetes 运行 `examples/full-backend` 生成的同一个 image 或 binary。

业务代码、API、facade 和 artifact 不随部署形态改变。拓扑只由配置决定：`N=1` 是普通 backend 进程，`N>1` 只增加执行面。任何目录下都不存在只在某种部署下才能用的应用写法。

- [Compose](compose/README.md)：`n1`、`nginx`、`caddy`、`split`、`full-stack` 五种拓扑。
- [EC2](ec2/README.md)：systemd 单元、环境预设和私有 VPC 网络。
- [Kubernetes](k8s/README.md)：Kustomize、Ingress、Gateway API 与两阶段回滚。
- [可观测性](observability/README.md)：Prometheus 规则、指标与处置说明。

`split` 拓扑用配置开关把公网连接与后台执行分到不同进程组，不引入第二套 API，也不公开执行类型选择器。

跨越不兼容 wire 变更（如 Fabric Hello version，见 [Fabric 传输](../docs/FABRIC-TRANSPORT.md)）的升级不能滚动：新旧 binary 之间建不成 session，必须先停掉全部实例再启动新 binary。Kubernetes 的做法见 [Kubernetes](k8s/README.md) 的滚动策略一节。

## 验证

```bash
KXED_DEPLOY_DOCKER=1 cargo xtask release --only compose
KXED_DEPLOY_DOCKER=1 cargo xtask release --only deploy-static
```

改动本目录任何资产都要跑这两条，另见 `verification-gates` rule 的额外触发条款。`KXED_DEPLOY_DOCKER=1` 让本机缺少的 promtool、kubeconform、actionlint、systemd-analyze、Caddy 与 NGINX 校验改在按 digest 固定的容器里运行；在 CI（`CI=true`）里缺任一校验工具都是 `FAIL`，不允许 `SKIP`。仓库的 `.github/workflows/deploy.yml` 在每次 push 与 pull request 上运行这两步，并构建 image、核对 `org.opencontainers.image.revision` 等于提交 SHA，再跑容器、EC2 proxy 与全部 Compose 拓扑的 smoke。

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

恢复后的行为：快照之后已经完成的 Task 回到未完成状态，租约到期后再执行一次，这与至少一次执行的合同一致，业务副作用必须幂等；快照之后触发过的 Cron occurrence 会再触发，接管时最多补 `tasks.cron.catch_up_limit` 个，超出的跳过；Resident 在下一次调用时由 `activate` 从恢复后的业务存储重建，写入是否被接受仍由业务存储按 fence 的条件写判定。

### 回退到上一版 binary

回退前先确认新 binary 没有写出旧 binary 读不懂的数据或 wire：

| 新版本带来的变化 | 旧 binary 的表现 | 回退前要做的事 |
|---|---|---|
| Task SQL 记录的 `format_version` 变化 | 健康检查与领取遇到其他 `format_version` 的记录返回 `CorruptRecord`，启动失败 | 不能直接回退：先让新 binary 把这类记录全部执行到终态并过结果保留期，或从升级前的备份恢复 |
| Task SQL 表结构新增列或新终态 | 以 [Task 存储合同](../capabilities/task/STORAGE.md) 的降级与回退一节为准 | 按该节处理 |
| Durable 帧版本升级 | 新 binary 能读旧版本的帧（v3 仍能读 v2 与 v1），旧 binary 读不懂新版本写出的帧 | 同 `format_version` 变化 |
| Fabric Hello version 变化 | 新旧进程之间建不成 session | 整批替换：全部停掉再启动旧 binary，不能滚动 |
| dispatch、Task、Event 或 Resident 的 wire 形状变化 | 形状不符的对端之间调用返回 `NoRoute`，`KxedFabricWireShapeMismatch` 告警 | 整批替换，或只回退没有改消息类型的 release |

上面几项都不涉及时，回退与升级相同，可以滚动。

产物按 revision 保留，回退只是切换到上一份：

- EC2：每个 release 放在 `/opt/kxed/releases/<revision>/`，含 binary 与它的 `kxed.sha256`；`/opt/kxed/bin/kxed-full-backend` 是指向当前 release binary 的符号链接，`kxed.service` 始终执行这个路径。回退时把链接指回上一个 revision、把该 revision 的 `kxed.sha256` 装到 `/etc/kxed/kxed.sha256`，再 `systemctl restart kxed`。安装步骤见 [EC2](ec2/README.md#安装应用)。
- Kubernetes：overlay 固定在 registry digest 上，回退就是用上一版的 digest 重新 apply，或 `kubectl -n kxed rollout undo deployment/<name>`；跨上表中需要整批替换的变化时按 [Kubernetes](k8s/README.md) 滚动策略一节的整批替换执行。

限流按来源分桶的前提是入口覆盖写入 `X-Forwarded-For`。Compose 的 `nginx`、`caddy`、`full-stack` 和 EC2 的 NGINX、Caddy preset 由同机代理用对端地址覆盖该 header，因此设 `security.trusted_proxy.policy = "forwarded_headers"`，每个客户端地址占一个限流桶；EC2 代理前面还有 ALB 时，代理看到的对端是 ALB 节点，要在代理上配置 ALB 网段的真实来源还原，否则同一 ALB 节点后的客户端共用一个桶。直连拓扑（Compose `n1`、`split`）与 Kubernetes Ingress、Gateway API 保持 `disabled`：前者的 header 由客户端控制，后者的 controller（如 Envoy Gateway 默认行为）会把对端地址追加到客户端带来的该 header 之后，而限流取最左一项，仍可伪造；确认 controller 已改为覆盖写入后才能切换。`disabled` 下 `security.rate_limit` 是整个进程公开 HTTP 与 WebSocket upgrade 的合并上限（默认 100 rps、burst 200），按容量把它调到与 `server.http.max_in_flight` 相称的值。

安全约束：运维端口只走私网；`fabric.psk` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。

## 内存分配器

kxed 的各项内存预算按框架持有的字节计量，进程 RSS 还取决于分配器怎样保留已释放的块。Linux glibc 的 malloc 默认给每个并发分配的线程一个 arena（上限为核数的 8 倍），Tokio 任务在 worker 间迁移时，每个 arena 各自留住接近一份工作集的已释放块且不还给系统。Event 64 MiB 进程预算下用 60 KiB payload 持续超限时，8 核主机上 RSS 每约 40 秒上一个台阶，180 秒内从 25 MiB 涨到约 400 MiB，撤负载后不回落；同一负载设 `MALLOC_ARENA_MAX=2` 后稳定在约 145 MiB，吞吐不变。这类保留会让进程撞到 EC2 unit 的 `MemoryMax=512M` 或 Kubernetes 的 `limits.memory` 被 OOM 杀掉。两处内存上限都按 [Kubernetes 部署的内存公式](k8s/README.md#内存上限) 由框架预算推导，EC2 的 `MemoryMax` 用同一个式子。

本目录的 image（`ENV`）与 EC2 unit（`Environment=`）都设 `MALLOC_ARENA_MAX=2`，Compose 与 Kubernetes 继承 image 的设置。自建 image 或 unit 运行 kxed binary 时同样设置它；改用 jemalloc、mimalloc 等全局分配器的应用以各自分配器的回收参数为准。macOS 的系统分配器不受此影响。

## 内核参数

Task 的 SQL 存储经 sqlx 连接 PostgreSQL 与 MySQL，sqlx 不提供 TCP keepalive 或 `TCP_USER_TIMEOUT`。数据库主机不回 RST 地失联时，已经发出的请求要等内核 TCP 重传耗尽才失败；Linux 由 `net.ipv4.tcp_retries2` 控制，默认 15 约为 15 分钟。建议在运行 kxed 的主机或 Pod 上设为 8（约 100 秒）：EC2 写入 `/etc/sysctl.d/`；Kubernetes 中该参数属于 network namespace，可通过 Pod `securityContext.sysctls` 设置，需要 kubelet 放行 unsafe sysctl。请求已被对端确认、回复丢失时客户端不再发包，重传超时不起作用，连接会一直等下去；自建连接池时，调用方放弃之后仍在独立任务里跑的提交、回滚与带闸门许可的工作只再续跑 `tasks.storage.connect_timeout`（默认 5s），到期丢弃，归还检查超时后连接被直接关闭，不等写缓冲写出，池名额与控制面许可随之交还。注入的连接池没有这道归还检查，不做截断。Redis/Valkey 客户端自带 unresponsive 检查与 TCP keepalive，Linux 上另设 `TCP_USER_TIMEOUT`，不依赖这个参数，见 [Redis Task 存储](../capabilities/task/REDIS.md) 与 [Redis plugin](../plugins/redis/README.md)。
