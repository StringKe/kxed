# EC2 部署

本目录在 Debian 或 Ubuntu（systemd + 私有 VPC DNS）云主机上直接部署 `kxed-example-full-backend` 二进制，同一份产物通过切换环境文件支持单机（N=1）、多机同构（`app` N>1）与执行面拆分（`split`）。

自有应用复用本目录资产前请对照 [改造清单](../README.md#改造清单) 修改路径与监听名（[`kxed.service`](kxed.service) 由内建 `service add` 同一份模板生成，改动须同步模板）；若单机自有应用无需本目录的目录划分，可直接执行 `sudo ./app setup --workdir /srv/app --startup` 一键初始化并注册服务（后续用 `service status|restart|disable|remove` 管理，见 [内建命令](../../docs/guide/09-commands.md#内建命令)）。

## 安装应用

### 1. 构建发布产物与校验和

在构建机编译携带提交号的 release 二进制，并生成绑定软链路径的 `kxed.sha256`（禁止在目标实例上各自重新编译）：

```bash
KXED_BUILD_REVISION="$(git rev-parse HEAD)" cargo build --locked --release -p kxed-example-full-backend
binary_sha256="$(sha256sum target/release/kxed-example-full-backend | awk '{print $1}')"
printf '%s  /opt/kxed/bin/kxed-example-full-backend\n' "$binary_sha256" > kxed.sha256
```

### 2. 安装版本目录与 systemd 单元

在每台 EC2 上创建无登录权限的 `kxed` 系统用户，按 revision 独立存放产物并更新符号链接与 `/etc/kxed/kxed.sha256`（`ExecStartPre` 每次启动强制校验 sha256）：

```bash
revision="$(git rev-parse HEAD)"
sudo useradd --system --home /nonexistent --shell /usr/sbin/nologin kxed
sudo install -d -o root -g root -m 0755 /opt/kxed/bin /etc/kxed "/opt/kxed/releases/$revision"
sudo install -o root -g root -m 0755 target/release/kxed-example-full-backend "/opt/kxed/releases/$revision/"
sudo install -o root -g root -m 0644 kxed.sha256 "/opt/kxed/releases/$revision/"
sudo ln -sfn "/opt/kxed/releases/$revision/kxed-example-full-backend" /opt/kxed/bin/kxed-example-full-backend
sudo install -o root -g root -m 0644 "/opt/kxed/releases/$revision/kxed.sha256" /etc/kxed/kxed.sha256
sudo sha256sum --check /etc/kxed/kxed.sha256
sudo install -o root -g root -m 0644 deploy/ec2/kxed.service /etc/systemd/system/
```

需回退到已安装的上一版本时（先按 [`deploy/README.md`](../README.md#数据层运维) 核对存储与通信兼容性；若需恢复上一版 `App::cron` 声明，在环境文件临时设 `KXED__TASKS__CRON__GENERATION=$(date +%s)` 并在下次升级前移除，见 [回退到上一版 binary](../README.md#回退到上一版-binary) 与 [TASK 第 5 节](../../capabilities/task/docs/TASK.md#5-trigger-和-cron-occurrence)）：

```bash
sudo ln -sfn "/opt/kxed/releases/$previous/kxed-example-full-backend" /opt/kxed/bin/kxed-example-full-backend
sudo install -o root -g root -m 0644 "/opt/kxed/releases/$previous/kxed.sha256" /etc/kxed/kxed.sha256
sudo systemctl restart kxed
```

### 3. 安装分层配置与生产凭据

安装基础配置层（必须删掉含公开演示密钥的 `environments/local`），并在 `/etc/kxed/config/environments/production/` 下以 `root:kxed`、`0640` 权限写入各实例共用的生产凭据。

`cargo xtask ec2-env-contract` 严禁将 `KXED__FABRIC__PSK`、`KXED__FABRIC__PSK_ACCEPT`、`KXED_CREDENTIALS_KEY`（见 [加密配置文件](../../docs/CONFIGURATION.md#加密配置文件)）、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY` 与 `KXED__SESSION__COOKIE__PROTECTION__KEY` 写进 `.env` 文件：

```bash
# 1) 安装基础配置目录（保留带 secure = true 的 production/session.toml，要求前置入口终止 TLS）
sudo install -d -o root -g kxed -m 0750 /etc/kxed/config
sudo cp -R examples/full-backend/config/. /etc/kxed/config/
sudo rm -r /etc/kxed/config/environments/local
sudo chown -R root:kxed /etc/kxed/config
sudo chmod -R u=rwX,g=rX,o= /etc/kxed/config
sudo install -d -o root -g kxed -m 0750 /etc/kxed/config/environments/production

# 2) 写入 JWT 密钥 auth.toml（ExecStartPre 强制检查可读，同一 target group 实例必须相同）
key="$(openssl rand -base64 48 | tr -d '\n')"
printf '[jwt]\nsecret = "%s"\n' "$key" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/auth.toml

# 3) 写入应用主密钥 app.toml（派生会话签名密钥，轮换见 crypto 轮换文档；另需配置业务库 database.toml）
app_key="$(openssl rand 64 | base64 | tr -d '\n')"
printf 'key = "%s"\n' "$app_key" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/app.toml

# 4) 写入 Task 存储配置 tasks.toml（ExecStartPre 强制检查可读；单机用下面模板，N>1 必须改为共享库 URL 与统一 namespace）
sudo install -o root -g kxed -m 0640 deploy/ec2/tasks-local.toml /etc/kxed/config/environments/production/tasks.toml

# 5) N>1 集群必配：写入统一 Fabric PSK（轮换见 Fabric 密钥轮换文档，缺此项非回环 Fabric 启动报 fabric.psk is required when Fabric binds or advertises a non-loopback address）
printf 'psk = "%s"\n' "$(openssl rand -hex 32)" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/fabric.toml

# 6) 多实例对外服务 HTTP 必配：写入共享 Redis 地址（Redis 须设 maxmemory-policy noeviction，结构参考 external/redis.toml）
: "${REDIS_URL:?set the shared Redis URL}"
printf 'url = "%s"\n' "$REDIS_URL" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/redis.toml
```

补充说明：受保护路由边界见 [full-backend 安全边界](../../examples/full-backend/README.md#安全边界)，配置项见 [配置参考](../../docs/CONFIGURATION.md)，密钥轮换见 [crypto 轮换](../../crates/core/src/crypto/README.md#轮换) 与 [Fabric 密钥轮换](../../crates/fabric/docs/FABRIC-TRANSPORT.md#密钥轮换)（安全边界见 [`SECURITY.md`](../../SECURITY.md)），存储连接池与 Redis 键空间见 [Task 存储合同](../../capabilities/task/docs/STORAGE.md)、[external 示例](../../examples/full-backend/config/environments/external/redis.toml) 与 [cache Redis 后端](../../plugins/cache/README.md#redis-后端)。自行组合 facade 的应用需显式开启 `task-sqlite`、`task-postgres`、`task-mysql` 或 `task-redis` feature。

### 4. 选择拓扑预设并启动服务

按下表挑选与拓扑及网关匹配的环境文件安装到 `/etc/kxed/kxed.env`（systemd `EnvironmentFile` 仅接受纯 `KEY=value`，严禁写行内注释）：

| 拓扑规模 | 进程职责 | 预设文件 | 公网接入方式 |
| --- | --- | --- | --- |
| N=1 | 全功能 backend（NGINX） | `kxed-n1-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| N=1 | 全功能 backend（stock Caddy） | `kxed-n1-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| `app` N>1 | 全功能 backend（NGINX） | `kxed-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| `app` N>1 | 全功能 backend（stock Caddy） | `kxed-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| `split` | `public`（NGINX） | `kxed-public-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| `split` | `public`（stock Caddy） | `kxed-public-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| `split` | `background` | `kxed-background.env` | 不挂公网 target group，不装 NGINX 或 Caddy |

| 预设角色 | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` | 进程内数据面与代理策略 |
| --- | --- | --- | --- | --- |
| `app` | 默认 `true` | 默认 `true` | 默认 `true` | N>1 设 `ALLOW_PROCESS_LOCAL=cache` 与三项 `redis` 后端，`forwarded_headers` |
| `public` | `true` | `false`（禁 Resident 托管） | `false` | 同 `app` N>1（Resident 改法见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)） |
| `background` | `false` | `true` | `true` | 设 `ALLOW_PROCESS_LOCAL=cache,session,rate_limit`，无需 Redis 与代理策略 |

预设关键参数核对（更多集群参数见 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值) 与 [来源地址与限流](../README.md#来源地址与限流)）：

- **私网地址替换**：N>1 预设中的示例 IP `10.0.1.10` 必须替换为本机真实私网 IP（严禁填 `0.0.0.0`、`127.0.0.1` 或公网地址），`kxed-seed.internal` 必须解析至存活节点的私网地址。
- **回环运维端口**：全部预设将 `KXED__SERVER__MANAGEMENT__BIND` 绑在 `127.0.0.1:9090`；同机运行 Prometheus agent 时须用 `--web.listen-address=127.0.0.1:9091` 避让 `9090` 端口。

安装环境文件、启动服务并核对探针与 systemd 硬限制（`LimitNOFILE=65536`、`TimeoutStopUSec=30s`）：

```bash
sudo install -o root -g kxed -m 0640 deploy/ec2/kxed-n1-nginx.env /etc/kxed/kxed.env
sudo systemctl daemon-reload
sudo systemctl enable --now kxed
curl --fail http://127.0.0.1:9090/healthz
curl --fail http://127.0.0.1:9090/readyz
curl --fail --silent http://127.0.0.1:9090/metrics | grep '^kxed_ready 1$'
systemctl show kxed -p LimitNOFILE -p TimeoutStopUSec
systemctl cat kxed | grep '^KillSignal=SIGTERM$'
systemctl cat kxed | grep '^ExecStartPre=/usr/bin/sha256sum --check /etc/kxed/kxed.sha256$'
```

## NGINX：HTTP、WebSocket、TCP 和 UDP

NGINX 同时代理 HTTP/WS（`80 -> 127.0.0.1:8080`）与四层业务 TCP/UDP（公网 `9443/9444 -> 127.0.0.1:19443/19444`，需发行版编译了 `--with-stream` 模块，参考 [ngx_stream_core_module](https://nginx.org/en/docs/stream/ngx_stream_core_module.html) 与 [ngx_stream_proxy_module](https://nginx.org/en/docs/stream/ngx_stream_proxy_module.html)）：

- **连接与缓冲调优**：固定 `worker_rlimit_nofile 65536`、单 worker `16384` 连接与单源 `limit_conn` 256；TCP 开 `so_keepalive=30s:10s:3` 与 `proxy_timeout 3600s`，UDP 设 `proxy_timeout 60s` 承载服务端 `bind` 回推；HTTP 开启 `proxy_request_buffering off`、`proxy_max_temp_file_size 0` 与异步批量日志（`buffer=64k flush=5s`，`/readyz` 免日志），杜绝根盘抖动阻塞 worker。
- **优雅停机对齐**：`kxed.conf` drop-in 覆盖发行版默认的 5s 强杀，改为发 `SIGQUIT` 并设 `TimeoutStopSec=30s` 匹配 `worker_shutdown_timeout 15s`；生产 TLS 可在 NGINX、前置 LB 或按 [进程内 TLS](../README.md#进程内-tls) 终止。

校验模块与语法后安装并重载 NGINX：

```bash
nginx -V 2>&1 | grep -- --with-stream
sudo nginx -t -c "$PWD/deploy/ec2/nginx/nginx.conf"
sudo install -o root -g root -m 0644 deploy/ec2/nginx/nginx.conf /etc/nginx/nginx.conf
sudo install -d -o root -g root -m 0755 /etc/systemd/system/nginx.service.d
sudo install -o root -g root -m 0644 deploy/ec2/nginx/kxed.conf /etc/systemd/system/nginx.service.d/kxed.conf
sudo systemctl daemon-reload
sudo nginx -t
sudo systemctl enable nginx
sudo systemctl reload-or-restart nginx
```

## Stock Caddy：HTTP 和 WebSocket

标准 Caddy 原生代理 HTTP 与 WebSocket（见 [Caddy reverse_proxy 文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy)），不含四层模块：业务 TCP `9443/tcp` 与 UDP `9444/udp` 由应用直接监听实例网卡并挂载至 AWS NLB target group（UDP target group 健康检查须配 Caddy 端口 `/readyz` 或 TCP `9443`，见 [AWS NLB Target Groups 文档](https://docs.aws.amazon.com/elasticloadbalancing/latest/network/load-balancer-target-groups.html)）。

生产环境将 `/etc/caddy/kxed.env` 中的 `CADDY_SITE_ADDRESS` 从默认 `http://localhost` 改为真实域名即可自动签发续期 HTTPS 证书；drop-in 同样固定 `LimitNOFILE=65536` 与 `TimeoutStopSec=30s`（对齐 `grace_period 15s`，见 [Security 和退出](../compose/README.md#security-和退出)），且与 NGINX 一样不对本机唯一 upstream 做主动或被动摘除。安装命令如下：

```bash
sudo install -o root -g caddy -m 0640 deploy/ec2/caddy/caddy.env /etc/caddy/kxed.env
sudo install -o root -g root -m 0644 deploy/ec2/caddy/Caddyfile /etc/caddy/Caddyfile
sudo install -d -o root -g root -m 0755 /etc/systemd/system/caddy.service.d
sudo install -o root -g root -m 0644 deploy/ec2/caddy/kxed.conf /etc/systemd/system/caddy.service.d/kxed.conf
sudo systemctl daemon-reload
caddy validate --config deploy/ec2/caddy/Caddyfile --adapter caddyfile
sudo systemctl enable caddy
sudo systemctl reload-or-restart caddy
systemctl show caddy -p LimitNOFILE
```

## Security Group

N>1 实例安全组最小入站白名单（N=1 仅监听回环，无需开放 `7900/7901`；`8080` 与 `9090` 严禁对公网或 LB 开放，规则语义见 [AWS 安全组文档](https://docs.aws.amazon.com/vpc/latest/userguide/security-group-rules.html)）：

| 端口 | 协议 | 允许来源 | 用途 |
| --- | --- | --- | --- |
| `80` 或 `443` | TCP | ALB、NLB 或受控客户端 CIDR | 公网 HTTP 与 WebSocket（含 LB `/readyz` 探测） |
| `9443` | TCP | NLB 安全组或受控客户端 CIDR | 业务 TCP 及 UDP target group 健康检查 |
| `9444` | UDP | NLB 安全组或受控客户端 CIDR | 业务 UDP |
| `7900` | TCP | 本应用安全组自引用（严禁 `0.0.0.0/0`） | 私网 Fabric session 加密通信 |
| `7901` | UDP | 本应用安全组自引用（严禁 `0.0.0.0/0`） | 私网成员 gossip |

## 上线验证

依次验证回环运维探针、公网代理 `/metrics` 拦截（必须回 `404`）、监听端口归属与代理转发的 `/readyz`（LB target group 健康检查必须配代理端口 `/readyz`，并留出 gossip 汇合加默认 7.5s Resident 接管门控余量，见 [`RESIDENT.md`](../../capabilities/resident/docs/RESIDENT.md)）：

```bash
curl --fail http://127.0.0.1:9090/healthz
curl --fail http://127.0.0.1:9090/readyz
curl --fail --silent http://127.0.0.1:9090/metrics | grep '^kxed_fabric_live_nodes '
test "$(curl --silent --output /dev/null --write-out '%{http_code}' http://127.0.0.1/metrics)" = 404
sudo ss -lntup | grep -E ':(80|7900|7901|9090|9443|9444|19443|19444)[[:space:]]'
curl --fail http://127.0.0.1/readyz
```

端口核对标准：NGINX 拓扑为公网 `80/9443/9444` 加回环 `8080/9090/19443/19444`；Caddy 拓扑为公网 `80/9443/9444` 加回环 `8080/9090`。

## 内存上限

`kxed.service` 默认配置 `MemoryMax=512M`，超限时由 cgroup OOM 单独重启应用进程而不波及同机 NGINX、Caddy 与 SSH。上线前请按 [Kubernetes 内存公式](../k8s/README.md#内存上限)（调大上传 `max_body_bytes` 时同步按并发数上调 `server.http.max_in_flight_body_bytes`）与压测峰值 RSS 修改该值，随后执行 `sudo systemctl daemon-reload && sudo systemctl restart kxed`。

## 存活探测与自动重启

- **配置错误防死循环重启**：`ExecStart` 在同一主进程内串联 `config check && exec <binary>`；配置不合法时主进程返回状态 78（见 [配置预检](../../docs/CONFIGURATION.md#配置预检)），命中 `RestartPreventExitStatus=78` 直接停在 failed 供人工排障，其余崩溃或 OOM 仍按 `Restart=on-failure` 在 2 秒后自动拉起：

```bash
journalctl -u kxed -n 50
sudo systemctl start kxed
```

- **进程假死定时自愈**：应用不使用 `sd_notify`（禁止设 `WatchdogSec`），改由独立 `kxed-liveness.timer`（开机 90s 首探、间隔 15s）调用 [`kxed-liveness.sh`](kxed-liveness.sh)，对运行满 60s 的实例请求 `127.0.0.1:9090/healthz`（单次超时 3s × 3 次；不探 `/readyz` 以免外部依赖故障引发无效重启），连续失败即执行 `systemctl --job-mode=fail try-restart kxed.service`：

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-liveness.sh /opt/kxed/bin/
sudo install -o root -g root -m 0644 deploy/ec2/kxed-liveness.service deploy/ec2/kxed-liveness.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now kxed-liveness.timer
systemctl list-timers kxed-liveness.timer
journalctl -u kxed-liveness --since "10 minutes ago"
```

可用 `sudo kill -STOP $(systemctl show kxed -p MainPID --value)` 演练假死，约 30s 内日志打印 `restarting kxed.service` 并拉起新 PID；整机失联或重启失败由 [`deploy/observability/README.md`](../observability/README.md) 的 `KxedTargetDown` 告警兜底。

## 执行运维命令

SSH 登录后严禁直接裸跑二进制（缺少运行用户、工作目录与环境变量），统一安装并经 [`kxed-command.sh`](kxed-command.sh)（通过 `systemd-run --pty --pipe` 完整复刻 `kxed.service` 的环境、目录与沙箱属性）执行运维子命令：

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-command.sh /opt/kxed/bin/
sudo /opt/kxed/bin/kxed-command.sh about
sudo /opt/kxed/bin/kxed-command.sh task dead list --json
sudo /opt/kxed/bin/kxed-command.sh cron list
sudo /opt/kxed/bin/kxed-command.sh stat --remote
```

先跑 `about` 确认环境为 `production`；非交互脚本或重定向管道中执行破坏性子命令须带 `--force`，完整清单见 [运维命令](../../docs/guide/09-commands.md#内建命令)。

## 发布和退出

滚动替换 `app` 或 `public` 实例前，先从所有负载均衡 target group 注销该实例并等待 draining 结束（NGINX 需保 UDP 回包映射时至少等满 60s），再停止服务等待 30s 优雅排空（构成见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)）：

```bash
sudo systemctl stop kxed
systemctl is-active kxed || true
systemctl show kxed -p Result -p ExecMainStatus
journalctl -u kxed --since "10 minutes ago"
```

副本数与滚动约束：`app` 推荐至少 3 台实例（quorum 2），单次停 1 台不影响 Resident 可用性（若仅 2 台实例且 quorum 2，停 1 台超 30s 会触发剩余实例 `/readyz` 回 503）；`split`（4 台实例，quorum 3）每次只能停 1 台，等其恢复入网后再操作下一台。

## 回到 N=1

将多实例集群安全缩回单台 N=1 实例（仅缩减拓扑规模，不换二进制）：

1. 确认保留实例沿用原共享 Task 库 URL 与 `namespace`，避免存量任务丢失。
2. 从 target group 注销全部实例等待排空，停止其余所有 `app`、`public`、`background` 节点，并清空私网 seed DNS 记录。
3. 在唯一保留实例上覆盖安装 `kxed-n1-nginx.env` 或 `kxed-n1-caddy.env`（`split` 必须切回全功能 `n1` 预设）。
4. 重启保留实例，验证单节点指标收敛后再重新挂回 target group：

```bash
sudo systemctl restart kxed
curl --fail http://127.0.0.1:9090/readyz
curl --fail http://127.0.0.1:9090/metrics | grep '^kxed_fabric_live_nodes 1$'
curl --fail http://127.0.0.1:9090/metrics | grep '^kxed_fabric_sessions 0$'
```

后续扩回 N>1 时，恢复私网 seed DNS 与含 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`（`app` 为 `3`、`split` 为 `4`）的集群预设，拉起全部节点待视图收敛后挂入流量（预设不固定 `node_id`/`generation`，`kxed_placement_unstable_identity` 为 `1` 属正常表现）。

本机执行 EC2 静态门禁与真实 NGINX/Caddy 全协议及优雅退出冒烟测试：

```bash
tests/deploy/static.sh
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/ec2-proxy-smoke.sh
```
