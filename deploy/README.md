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
deploy/compose/validate.sh
tests/deploy/static.sh
```

改动本目录任何资产都要跑这两条，另见 `verification-gates` rule 的额外触发条款。

限流按来源分桶的前提是入口覆盖写入 `X-Forwarded-For`。Compose 的 `nginx`、`caddy`、`full-stack` 和 EC2 的 NGINX、Caddy preset 由同机代理用对端地址覆盖该 header，因此设 `security.trusted_proxy.policy = "forwarded_headers"`，每个客户端地址占一个限流桶；EC2 代理前面还有 ALB 时，代理看到的对端是 ALB 节点，要在代理上配置 ALB 网段的真实来源还原，否则同一 ALB 节点后的客户端共用一个桶。直连拓扑（Compose `n1`、`split`）与 Kubernetes Ingress、Gateway API 保持 `disabled`：前者的 header 由客户端控制，后者的 controller（如 Envoy Gateway 默认行为）会把对端地址追加到客户端带来的该 header 之后，而限流取最左一项，仍可伪造；确认 controller 已改为覆盖写入后才能切换。`disabled` 下 `security.rate_limit` 是整个进程公开 HTTP 与 WebSocket upgrade 的合并上限（默认 100 rps、burst 200），按容量把它调到与 `server.http.max_in_flight` 相称的值。

安全约束：运维端口只走私网；`fabric.psk` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。

## 内存分配器

kxed 的各项内存预算按框架持有的字节计量，进程 RSS 还取决于分配器怎样保留已释放的块。Linux glibc 的 malloc 默认给每个并发分配的线程一个 arena（上限为核数的 8 倍），Tokio 任务在 worker 间迁移时，每个 arena 各自留住接近一份工作集的已释放块且不还给系统。Event 64 MiB 进程预算下用 60 KiB payload 持续超限时，8 核主机上 RSS 每约 40 秒上一个台阶，180 秒内从 25 MiB 涨到约 400 MiB，撤负载后不回落；同一负载设 `MALLOC_ARENA_MAX=2` 后稳定在约 145 MiB，吞吐不变。这类保留会让进程撞到 EC2 unit 的 `MemoryMax=512M` 或 Kubernetes 的 `limits.memory` 被 OOM 杀掉。

本目录的 image（`ENV`）与 EC2 unit（`Environment=`）都设 `MALLOC_ARENA_MAX=2`，Compose 与 Kubernetes 继承 image 的设置。自建 image 或 unit 运行 kxed binary 时同样设置它；改用 jemalloc、mimalloc 等全局分配器的应用以各自分配器的回收参数为准。macOS 的系统分配器不受此影响。

## 内核参数

Task 的 SQL 存储经 sqlx 连接 PostgreSQL 与 MySQL，sqlx 不提供 TCP keepalive 或 `TCP_USER_TIMEOUT`。数据库主机不回 RST 地失联时，已经发出的请求要等内核 TCP 重传耗尽才失败；Linux 由 `net.ipv4.tcp_retries2` 控制，默认 15 约为 15 分钟。建议在运行 kxed 的主机或 Pod 上设为 8（约 100 秒）：EC2 写入 `/etc/sysctl.d/`；Kubernetes 中该参数属于 network namespace，可通过 Pod `securityContext.sysctls` 设置，需要 kubelet 放行 unsafe sysctl。请求已被对端确认、回复丢失时客户端不再发包，重传超时不起作用，连接会一直等下去；自建连接池时，调用方放弃之后仍在独立任务里跑的提交、回滚与带闸门许可的工作只再续跑 `tasks.storage.connect_timeout`（默认 5s），到期丢弃，归还检查超时后连接被直接关闭，不等写缓冲写出，池名额与控制面许可随之交还。注入的连接池没有这道归还检查，不做截断。Redis/Valkey 客户端自带 unresponsive 检查与 TCP keepalive，Linux 上另设 `TCP_USER_TIMEOUT`，不依赖这个参数，见 [Redis Task 存储](../capabilities/task/REDIS.md) 与 [Redis plugin](../plugins/redis/README.md)。
