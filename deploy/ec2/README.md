# EC2 部署

在 Debian 或 Ubuntu 上用 systemd 托管 `kxed-example-full-backend`。多机部署需要私有 VPC DNS、共享任务库和统一密钥。先选[环境预设](#4-选择拓扑预设并启动服务)，再安装同一份产物。

自有应用先按[改造清单](../PACKAGING.md#改造清单)调整路径和监听名。单机也可用 `sudo ./app setup --workdir /srv/app --startup`。见[服务命令](../../docs/guide/04-commands.md#内建命令)。

## 安装应用

### 1. 构建发布产物与校验和

在构建机编译携带提交号的 release 二进制，并生成绑定软链路径的 `kxed.sha256`（禁止在目标实例上各自重新编译）：

```bash
KXED_BUILD_REVISION="$(git rev-parse HEAD)" cargo build --locked --release -p kxed-example-full-backend
binary_sha256="$(sha256sum target/release/kxed-example-full-backend | awk '{print $1}')"
printf '%s  /opt/kxed/bin/kxed-example-full-backend\n' "$binary_sha256" > kxed.sha256
```

### 2. 安装版本目录与 systemd 单元

将同一提交的二进制、`kxed.sha256`、`deploy/ec2/` 和示例配置复制到每台实例，保留相对路径。将 `revision` 设为构建机上的提交号。仅首次安装时创建系统用户。

```bash
: "${revision:?请先设置构建时的提交号}"
id -u kxed >/dev/null 2>&1 || sudo useradd --system --home /nonexistent --shell /usr/sbin/nologin kxed
sudo install -d -o root -g root -m 0755 /opt/kxed/bin /etc/kxed "/opt/kxed/releases/$revision"
sudo install -o root -g root -m 0755 target/release/kxed-example-full-backend "/opt/kxed/releases/$revision/"
sudo install -o root -g root -m 0644 kxed.sha256 "/opt/kxed/releases/$revision/"
sudo ln -sfn "/opt/kxed/releases/$revision/kxed-example-full-backend" /opt/kxed/bin/kxed-example-full-backend
sudo install -o root -g root -m 0644 "/opt/kxed/releases/$revision/kxed.sha256" /etc/kxed/kxed.sha256
sudo sha256sum --check /etc/kxed/kxed.sha256
sudo install -o root -g root -m 0644 deploy/ec2/kxed.service /etc/systemd/system/
```

`sha256sum` 输出 `OK` 后再继续。每次启动时，`ExecStartPre` 都会重新校验符号链接指向的文件。

### 3. 安装分层配置与生产凭据

以下命令供**全新单机**安装。更新时保留已有生产配置。多机部署只生成一份凭据，经密钥管理系统分发到各节点，不能在每台机器上独立生成。

生产文件放在 `/etc/kxed/config/environments/production/`，属主 `root:kxed`，权限 `0640`。基础目录中去掉带演示密钥的 `environments/local`。

`cargo xtask ec2-env-contract` 严禁将 `KXED__FABRIC__PSK`、`KXED__FABRIC__PSK_ACCEPT`、`KXED_CREDENTIALS_KEY`（见 [加密配置文件](../../docs/reference/CONFIGURATION.md#加密配置文件)）、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY` 与 `KXED__SESSION__COOKIE__PROTECTION__KEY` 写进 `.env` 文件。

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

```

### 多机凭据

| 文件 | 核对内容 |
| --- | --- |
| `auth.toml`、`app.toml` | 同组实例使用同一份密钥，见[应用密钥轮换](../../crates/core/src/crypto/README.md#轮换) |
| `tasks.toml` | 将单机模板换为共享库 URL 和统一 `namespace`。核对[任务驱动和表](../../crates/runtime/docs/STORAGE.md) |
| `fabric.toml` | 生成一次 `openssl rand -hex 32`，将同一值写入各节点的 `psk`。非回环地址缺 PSK 时启动失败。见[密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换) |
| `redis.toml` | 多实例 HTTP 节点使用[共享 Redis](../../examples/full-backend/config/environments/external/redis.toml)，设 `maxmemory-policy noeviction` |
| `database.toml` | 按[示例应用](../../examples/full-backend/README.md#安全边界)提供业务库连接参数，启动前检查连接池上限 |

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

以下示例使用单机 NGINX。其他拓扑替换首行环境文件。预期两个探针都返回 200，`kxed_ready` 为 1，`LimitNOFILE=65536`、`TimeoutStopUSec=30s`。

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

生产环境将 `/etc/caddy/kxed.env` 中的 `CADDY_SITE_ADDRESS` 从默认 `http://localhost` 改为真实域名即可自动签发续期 HTTPS 证书；drop-in 同样固定 `LimitNOFILE=65536` 与 `TimeoutStopSec=30s`（对齐 `grace_period 15s`，见 [Security 和退出](../compose/README.md#容器权限与停机)），且与 NGINX 一样不对本机唯一 upstream 做主动或被动摘除。安装命令如下：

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

依次验证回环运维探针、公网代理 `/metrics` 拦截（必须回 `404`）、监听端口归属与代理转发的 `/readyz`（LB target group 健康检查必须配代理端口 `/readyz`，并留出 gossip 汇合加默认 7.5s Resident 接管门控余量，见 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)）：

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

`kxed.service` 使用 `Type=notify`，通过 `sd_notify` 报告状态。`WatchdogSec=30s` 监测主进程心跳。

`ExecStart` 先运行 [`config check`](../../docs/reference/CONFIGURATION.md#配置预检)。若配置预检失败，`RestartPreventExitStatus=78` 会阻止重复启动。查日志、修正配置后手动启动。其他异常或 OOM 触发 `Restart=on-failure`，间隔 2 秒。

```bash
journalctl -u kxed -n 50
sudo systemctl start kxed
```

[`kxed-liveness.timer`](kxed-liveness.timer) 补充检查 HTTP 监听。开机 90s 后开始，间隔 15s。[探测脚本](kxed-liveness.sh)只检查已运行 60s 的实例。

脚本请求 `127.0.0.1:9090/healthz`。每次超时 3s，连续失败 3 次执行 `systemctl --job-mode=fail try-restart kxed.service`。外部依赖导致的 `/readyz` 失败不会触发重启。

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-liveness.sh /opt/kxed/bin/
sudo install -o root -g root -m 0644 deploy/ec2/kxed-liveness.service deploy/ec2/kxed-liveness.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now kxed-liveness.timer
systemctl list-timers kxed-liveness.timer
journalctl -u kxed-liveness --since "10 minutes ago"
```

确认定时器在 `list-timers` 中出现。若日志反复出现 `restarting kxed.service`，核对管理地址和启动日志。整机失联或重启失败时检查 [`KxedTargetDown`](../observability/README.md#告警处置速查)。

## 执行运维命令

SSH 登录后严禁直接裸跑二进制（缺少运行用户、工作目录与环境变量），统一安装并经 [`kxed-command.sh`](kxed-command.sh)（通过 `systemd-run --pty --pipe` 完整复刻 `kxed.service` 的环境、目录与沙箱属性）执行运维子命令：

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-command.sh /opt/kxed/bin/
sudo /opt/kxed/bin/kxed-command.sh about
sudo /opt/kxed/bin/kxed-command.sh task dead list --json
sudo /opt/kxed/bin/kxed-command.sh cron list
sudo /opt/kxed/bin/kxed-command.sh stat --remote
```

先跑 `about` 确认环境为 `production`；非交互脚本或重定向管道中执行破坏性子命令须带 `--force`，完整清单见 [运维命令](../../docs/guide/04-commands.md#内建命令)。

## 发布和退出

滚动替换 `app` 或 `public` 实例前，先从所有负载均衡目标组注销该实例并等待摘流结束。NGINX 若要保留 UDP 回包映射，至少等满 60 秒。后台机的探针走 `127.0.0.1:9090`，主 HTTP 端口可以没有进程监听。

对于执行任务的 `app` 或 `background` 实例，先确认其他节点可以接手，再在待退主机上运行以下命令。

```bash
sudo /opt/kxed/bin/kxed-command.sh drain --wait --timeout 30s
sudo /opt/kxed/bin/kxed-command.sh drain --status
```

确认 `draining=true` 且 `in_flight=0` 后再停止服务。若发布取消且尚未停机，运行 `sudo /opt/kxed/bin/kxed-command.sh drain --resume` 并重新查状态。`TimeoutStopSec=30s` 从 systemd 停止服务时生效，预排空可提前完成。见[生命周期](../../docs/reference/SPEC.md#13-生命周期)。

```bash
sudo systemctl stop kxed
systemctl is-active kxed || true
systemctl show kxed -p Result -p ExecMainStatus
journalctl -u kxed --since "10 minutes ago"
```

副本数与滚动约束：`app` 推荐至少 3 台实例（quorum 2），单次停 1 台不影响 Resident 可用性（若仅 2 台实例且 quorum 2，停 1 台超 30s 会触发剩余实例 `/readyz` 回 503）；`split`（4 台实例，quorum 3）每次只能停 1 台，等其恢复入网后再操作下一台。

### 切回已安装的版本

先核对[存储格式、通信版本和 Cron 代次](../RECOVERY.md#回退到上一版-binary)。仅在旧版本可读取当前数据后执行。设置 `previous` 为已安装的目标提交号，更新链接和校验文件后重启服务。

```bash
: "${previous:?请先指定已安装的版本}"
sudo ln -sfn "/opt/kxed/releases/$previous/kxed-example-full-backend" /opt/kxed/bin/kxed-example-full-backend
sudo install -o root -g root -m 0644 "/opt/kxed/releases/$previous/kxed.sha256" /etc/kxed/kxed.sha256
sudo sha256sum --check /etc/kxed/kxed.sha256 && sudo systemctl restart kxed
```

再按[上线验证](#上线验证)确认就绪和端口隔离。协议不兼容时全组按[整批替换](../RECOVERY.md#不能滚动的升级)执行。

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
