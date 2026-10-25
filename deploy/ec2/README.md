# EC2 部署

这里部署同一个 `kxed-example-full-backend` 二进制。N=1 和 N>1 的业务代码、API 与 artifact 相同，环境文件只声明监听和私网成员拓扑；新增 EC2 只是在负载均衡器后增加执行面。示例假定 Debian 或 Ubuntu、systemd，以及私有 VPC DNS。自有应用复用这些文件前按 [改造清单](../README.md#改造清单) 改掉 binary 路径、配置目录与具名监听。

## 安装应用

在发布构建机执行：

```bash
KXED_BUILD_REVISION="$(git rev-parse HEAD)" cargo build --locked --release -p kxed-example-full-backend
binary_sha256="$(sha256sum target/release/kxed-example-full-backend | awk '{print $1}')"
printf '%s  /opt/kxed/bin/kxed-example-full-backend\n' "$binary_sha256" > kxed.sha256
```

`KXED_BUILD_REVISION` 在编译期写进 `kxed_build_info` 的 `revision` label，同一 job 的实例跑着不同 revision 时 `KxedBuildRevisionMismatch` 据此告警。把 `kxed.sha256` 与 binary 一起作为同一 release artifact 发布。systemd 在每次启动前执行 `sha256sum --check`，checksum 不一致或文件缺失时拒绝启动；不要从实例本地重新编译不同产物。

在每台 EC2 创建系统用户，把产物装进按 revision 分开的目录，再让 `/opt/kxed/bin/kxed-example-full-backend` 指向它。checksum 文件里写的是这个链接路径，`sha256sum --check` 跟随链接校验当前 release 的 binary；上一版的目录保留在原处，回退时把链接指回去，见 [`deploy/README.md`](../README.md#数据层运维)：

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

回退到已安装的上一版时，把 `previous` 设为它的 revision：

```bash
sudo ln -sfn "/opt/kxed/releases/$previous/kxed-example-full-backend" /opt/kxed/bin/kxed-example-full-backend
sudo install -o root -g root -m 0644 "/opt/kxed/releases/$previous/kxed.sha256" /etc/kxed/kxed.sha256
sudo systemctl restart kxed
```

上一版能否直接回退取决于新版本是否改了存储格式或 wire，先按 [`deploy/README.md`](../README.md#数据层运维) 的对照表确认。

`App::cron` 计划的代次缺省取 binary 的构建时刻（构建设了固定 `SOURCE_DATE_EPOCH` 时的前提见 [回退到上一版 binary](../README.md#回退到上一版-binary)），发布不用改环境文件：滚动发布中重启的旧版本进程代次更低，不会取消或改写新版本声明的计划。回退到上一版 binary 时新版本加的计划继续保留；要让上一版的 `App::cron` 声明重新生效，在环境文件里设 `KXED__TASKS__CRON__GENERATION=$(date +%s)`（回退时刻，大于新版本构建时刻），下次发布前从环境文件删掉这一行。判定规则见 [SPEC 第 7.5 节](../../docs/SPEC.md#75-trigger-和-cron-occurrence)。

选择拓扑和入口后，把下表对应的环境文件安装为 `/etc/kxed/kxed.env`：

| 拓扑 | 进程职责 | 环境文件 | 公网入口 |
|---|---|---|---|
| N=1 | 普通 backend，NGINX | `kxed-n1-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| N=1 | 普通 backend，stock Caddy | `kxed-n1-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| app N>1 | 普通 backend，NGINX | `kxed-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| app N>1 | 普通 backend，stock Caddy | `kxed-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| split | public，NGINX | `kxed-public-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| split | public，stock Caddy | `kxed-public-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| split | background | `kxed-background.env` | 不加入公网 target group，不运行 NGINX 或 Caddy |

所有文件都选择 `KXED_ENV=production`，并且只使用统一的 `KXED__<namespace>__<path>` 环境变量。app preset 故意不写 capability 开关，以使用框架的普通 backend 默认值；split preset 的开关如下：

| preset | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| app | 默认 `true` | 默认 `true` | 默认 `true` |
| public | `true` | `false` | `false` |
| background | `false` | `true` | `true` |

每台实例都运行同一个 binary。全部 preset 设置 `KXED_CONFIG_DIR=/etc/kxed/config`。该目录分两层，与 image 的 `/etc/kxed` 布局相同：顶层是 `examples/full-backend/config` 的基础配置（server、session cookie 名、Task 并发、database 连接池、Fabric cluster id 等），`environments/production/` 是 production overlay，仓库只在里面放了把 session cookie 设为 `Secure` 的 `session.toml`，部署方再写入存储地址与密钥，按字段叠加在同名基础文件之上。基础文件不能被部署方的文件整体替换，否则基础层字段会退回框架默认值。安装基础层：

```bash
sudo install -d -o root -g kxed -m 0750 /etc/kxed/config
sudo cp -R examples/full-backend/config/. /etc/kxed/config/
sudo rm -r /etc/kxed/config/environments/local
sudo chown -R root:kxed /etc/kxed/config
sudo chmod -R u=rwX,g=rX,o= /etc/kxed/config
sudo install -d -o root -g kxed -m 0750 /etc/kxed/config/environments/production
```

`environments/local/` 带仓库里公开的演示密钥，安装时删掉它，与 image 一致；full-backend 选中 `local` 而 HTTP 绑在回环之外时也拒绝启动。启动前必须在 overlay 提供 `tasks.toml`，unit 按 env 文件里的 `KXED_CONFIG_DIR` 与 `KXED_ENV` 检查 `${KXED_CONFIG_DIR}/environments/${KXED_ENV}/tasks.toml` 可读，目录拼错时 unit 与应用都拒绝启动，不会回落到本机 SQLite；Task 数据库无法连接或初始化时启动失败。`StateDirectory=kxed` 创建由应用用户持有的 `/var/lib/kxed`，不放宽其他目录的只读保护。

overlay 还必须提供 full-backend 的生产取值，包括 `database.toml` 的业务数据库 URL、`app.toml` 的 `app.key`（session cookie 密钥由它派生）和 `auth.toml` 的 JWT 签名密钥；多实例对外服务 HTTP 的 preset 同时提供 `redis.toml`（见下文）。业务数据库和 Task 数据源分别配置。生产密钥由部署方生成并保密安装，不能沿用示例密钥。EC2 proxy smoke 在本机测试容器使用同一布局：复制 `examples/full-backend/config` 作为基础层，把 `tasks-local.toml` 与本次随机生成的 `auth.toml` 放进 production overlay，并经环境注入本次随机生成的显式 `session.cookie.protection.key`。

`auth.toml` 的 `[jwt] secret`（即 `auth.jwt.secret`）是 `/ws`、`/push`、`/broadcast`、`/jobs`、`/compute` 等受保护路由的 HS256 签名密钥，访问规则见 [full-backend 安全边界](../../examples/full-backend/README.md#安全边界)。unit 用 `ExecStartPre` 检查 `${KXED_CONFIG_DIR}/environments/${KXED_ENV}/auth.toml` 可读，`ExecStart` 先运行同一个 binary 的 `config check` 预检全部配置再启动服务，密钥缺失或为空时预检把 `config check: FAIL` 报告写进 journal，服务不启动，也不自动重启（见[存活探测与自动重启](#存活探测与自动重启)）。同一 target group 后的全部实例必须写入同一把密钥，签发 token 的服务持有同一把密钥：

```bash
key="$(openssl rand -base64 48 | tr -d '\n')"
printf '[jwt]\nsecret = "%s"\n' "$key" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/auth.toml
```

`app.toml` 的 `key`（即 `app.key`）是应用主密钥，格式与 session cookie 密钥的派生见 [配置参考](../../docs/CONFIGURATION.md) 的 `app.key` 一行；显式写 `session.cookie.protection.key` 时 session 只用它。两者都没有时预检报缺 `app.key`，服务不启动；unit 不单独检查 `app.toml`。同一 target group 后的全部实例必须写入同一把密钥，否则请求换到另一台实例时 cookie 验签失败，换 key 按 [crypto 轮换](../../crates/core/src/crypto/README.md#轮换) 进行。基础层复制过来的 `environments/production/session.toml` 只有 `[cookie] secure = true`，保持不动；浏览器只在 HTTPS 上回传 `Secure` cookie，入口必须终止 TLS：

```bash
app_key="$(openssl rand 64 | base64 | tr -d '\n')"
printf 'key = "%s"\n' "$app_key" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/app.toml
```

仅使用本机持久数据时安装 SQLite 配置：

```bash
sudo install -o root -g kxed -m 0640 deploy/ec2/tasks-local.toml /etc/kxed/config/environments/production/tasks.toml
```

跨实例执行时，部署方必须向全部实例提供同一共享数据库 URL 和 namespace；数据库不能是每台机器各自的 SQLite 文件。overlay `tasks.toml` 的 `[storage]` 必须设置实际 `url`，建议显式设置 `namespace = "kxed-production"`。URL 由 secret manager 提供，文件以 `root:kxed`、`0640` 安装，不能提交凭据。连接池与超时字段见 [Task 存储合同](../../capabilities/task/STORAGE.md)。

full-backend image 和 binary 已启用 SQLite、PostgreSQL、MySQL、Redis 与 Valkey Task 驱动。SQLite Task 驱动始终编译；自行组合 facade 的应用按共享数据源打开 `task-postgres`、`task-mysql` 或 `task-redis` feature。扩缩容和滚动替换必须保留数据源与 namespace，不能用本机示例覆盖共享存储。

distributed preset 的 Fabric 预共享密钥也由运维放进 production overlay，env 文件本身不承载密钥：

```bash
printf 'psk = "%s"\n' "$(openssl rand -hex 32)" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/fabric.toml
```

同一执行面的全部实例必须写入同一个 PSK。轮换时在同一个 `fabric.toml` 里另写只用于接收的 `psk_accept`，按 [Fabric 密钥轮换](../../docs/FABRIC-TRANSPORT.md#密钥轮换) 的三阶段逐台重启，不必整批停机。unit 的文件检查只保证 Task 与 auth 配置存在，不验证 `fabric.toml`；N>1 文件的 Fabric 端点不是 loopback，缺失 Fabric PSK 时进程启动即失败，报 `fabric.psk is required when Fabric binds or advertises a non-loopback address`。密钥的安全属性、边界与轮换流程见 [`SECURITY.md`](../../SECURITY.md)。`cargo xtask ec2-env-contract` 拒绝 env 文件里出现 `KXED__FABRIC__PSK`、`KXED__FABRIC__PSK_ACCEPT`、[加密配置文件](../../docs/CONFIGURATION.md#加密配置文件) 的密钥 `KXED_CREDENTIALS_KEY`、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY` 与 `KXED__SESSION__COOKIE__PROTECTION__KEY`：env 文件随 preset 入库，PSK 写进挂载的 `fabric.toml`，其余密钥写进 production overlay 或由部署平台的 secret 注入进程环境。

全部 preset 都设置 `KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090`，`/healthz`、`/readyz`、`/metrics` 只在这个 loopback 运维端口应答，业务端口 `8080` 对它们返回 404；`kxed-background.env` 关闭了公开连接，它的 `8080` 绑在 loopback 并同样提供这三个路径。本机 Prometheus agent 抓 `9090`。Prometheus（含 agent 模式）默认在 `0.0.0.0:9090` 监听自身的 web 端口，同机运行时必须用 `--web.listen-address` 换到其他端口（例如 `127.0.0.1:9091`），否则后启动的一方绑定失败退出。load balancer 到不了 loopback，因此公网代理在 `80` 端口把 `/readyz` 转到 `127.0.0.1:9090`，所有 preset 的 target group 都用代理的 `/readyz`。

N=1 文件把 Fabric 和 gossip 留在 loopback，seeds 为空，可以直接作为普通 backend 使用。N>1 文件中的 `10.0.1.10` 必须改为当前实例的私网地址，`kxed-seed.internal` 必须解析到至少一个存活 seed 的私网地址。`KXED__FABRIC__CLUSTER__ADVERTISE` 和 `KXED__FABRIC__GOSSIP__ADVERTISE` 只能发布其他实例可达的私网地址，不能发布 `0.0.0.0`、`127.0.0.1` 或公网反向代理地址。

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

`LimitNOFILE` 必须是 `65536`，`TimeoutStopUSec` 必须是 `20s`。替换 binary 时必须在同一次维护操作中安装对应的 `/etc/kxed/kxed.sha256`，再 restart；checksum 门禁失败时保留旧进程或保持服务停止，不能跳过 `ExecStartPre`。主机 Prometheus agent 只抓 loopback `9090` 的 metrics；`8080` 与 `9090` 都不加入公网 Security Group 或 load balancer target group。

普通 `app` preset 不设置 capability 开关，框架默认同时开启公网连接、Task executor 和 Cron scheduler。`split` 中，public preset 通过 `KXED__TASKS__EXECUTION__ENABLED=false` 和 `KXED__TASKS__SCHEDULING__ENABLED=false` 只持有公网协议连接，并已代为设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`；background preset 通过 `KXED__SERVER__PUBLIC__ENABLED=false` 只执行 Task 和 Cron。两组仍运行同一个二进制和同一份业务代码。让 Resident 落在 public preset 的改法见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)。

N>1 preset 显式写出的判死与接管旋钮，以及 `KXED__FABRIC__ALLOW_PROCESS_LOCAL` 的含义，见 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值)。

EC2 的 `EnvironmentFile` 只接受严格的 `KEY=value`，不能写注释，因此这些取值的含义只在本文件里说明。多实例对外服务 HTTP 的 `kxed-nginx.env`、`kxed-caddy.env`、`kxed-public-nginx.env` 与 `kxed-public-caddy.env` 只写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache`：session 与限流必须落在共享 Redis，这些文件把 `KXED__SESSION__BACKEND`、`KXED__CACHE__BACKEND` 与 `KXED__SECURITY__RATE_LIMIT__BACKEND` 都写成 `redis`，限流计数全集群共用。这些 preset 因此要求 production overlay 另有 `redis.toml`，缺 `url` 时预检与启动都失败：

```bash
: "${REDIS_URL:?set the shared Redis URL}"
printf 'url = "%s"\n' "$REDIS_URL" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/environments/production/redis.toml
```

字段与连接池见 [external 示例](../../examples/full-backend/config/environments/external/redis.toml)。cache 与 session 写进同一个 Redis：缓存值的键形如 `kxed:cache:default:<generation>:*`，`try_lock` 与 `run_exclusive` 的锁 key 形如 `kxed:cache:default:lock:<key>`，都带 `PX` 过期，按两者的总量设置该 Redis 的 `maxmemory`。`maxmemory-policy` 设为 `noeviction`：内存写满后 cache 与 session 的新写入报错，已有的锁与会话保留到各自的期限；其他淘汰策略会提前删掉锁与会话，见 [cache README 的 Redis 后端](../../plugins/cache/README.md#redis-后端)。不对外服务 HTTP 的 `kxed-background.env` 写 `cache,session,rate_limit`，不需要 Redis。N=1 preset 不加这个键。

对外服务 HTTP 的 NGINX 与 Caddy preset 都写 `KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`：同机代理覆盖 `X-Forwarded-For`，限流按客户端地址分桶。`kxed-background.env` 关闭了公开连接，不需要这个键。取值原则见 [来源地址与限流](../README.md#来源地址与限流)。WebSocket、SSE 与流式 gRPC 的连接准入按 Security 还原的客户端地址计来源；业务 TCP 经 loopback 转发，连接准入看到的来源在 `server.connections.exempt_sources` 默认的 `127.0.0.0/8` 里，不需要另写；单客户端的长连接上限由 `nginx/nginx.conf` 的 `limit_conn`（HTTP 与 stream 各 256）承担，Caddy 没有按客户端的连接数上限。

## NGINX：HTTP、WebSocket、TCP 和 UDP

NGINX 的 HTTP proxy 自动转发 WebSocket upgrade；`stream` 同时代理业务 TCP 和 UDP。应用的业务 TCP、UDP 分别监听 loopback `19443`、`19444`，NGINX 独占公网 `9443`、`9444`，避免同一主机上的 wildcard/loopback bind 冲突。应用的 TCP keepalive 只覆盖 NGINX 到应用的 loopback 一跳，业务 TCP 的 `listen` 因此带 `so_keepalive=30s:10s:3`，静默消失的客户端约 60 秒断开；`proxy_timeout 3600s` 是在线空闲连接的上限，keepalive 探测不计为读写，超过 1 小时不收发数据的连接被 NGINX 切断，需要更长空闲的业务协议自带心跳。UDP session 不设置 `proxy_responses` 上限；应用地址映射空闲 30s，NGINX 使用严格更长的 `proxy_timeout 60s` 保持入口映射，因此 `bind` 后的服务端 push 可在应用活动期内返回客户端。配置固定 `worker_rlimit_nofile 65536` 和每 worker 16384 connections，避免 proxy 的 client/upstream 双 fd 在框架 4096 连接上限之前成为单 worker 瓶颈。发行版必须包含 `ngx_stream_proxy_module`，该模块不是所有 NGINX 构建的默认模块。安装后先检查：

```bash
nginx -V 2>&1 | grep -- --with-stream
sudo nginx -t -c "$PWD/deploy/ec2/nginx/nginx.conf"
```

`worker_shutdown_timeout 15s` 限制 graceful shutdown 等待现有连接的时间。发行版自带的 `nginx.service` 只给停止留 5 秒（Debian 与 Ubuntu 的 `ExecStop` 是 `--retry QUIT/5`，Fedora 系是 `TimeoutStopSec=5`），会把这 15 秒截掉；drop-in `kxed.conf` 清空 `ExecStop`，改为直接发 `SIGQUIT` 并把 `TimeoutStopSec` 设为 `20s`。NGINX 与应用的停止窗口因此均至少为 20 秒，避免 UDP session 的 60 秒空闲超时导致代理被强制终止。`tests/deploy/ec2-proxy-smoke.sh` 验证协议后分别检查代理和应用的退出码为 0。

NGINX 与 SQLite WAL、journald 共用根盘。脏页回写节流、jbd2 提交或 fsfreeze 时，worker 对磁盘的同步写会阻塞，同一 worker 上的 HTTP、WebSocket 与 stream 连接一起停顿，target group 经 `80` 探测 `/readyz` 超时会摘掉健康实例。因此访问日志以 `buffer=64k flush=5s` 批量写入，`/readyz` 不写访问日志；`location /` 设 `proxy_request_buffering off` 与 `proxy_max_temp_file_size 0`，请求体与响应体都直接在客户端和应用之间流转，不落临时文件。

将配置安装后验证并 reload NGINX：

```bash
sudo install -o root -g root -m 0644 deploy/ec2/nginx/nginx.conf /etc/nginx/nginx.conf
sudo install -d -o root -g root -m 0755 /etc/systemd/system/nginx.service.d
sudo install -o root -g root -m 0644 deploy/ec2/nginx/kxed.conf /etc/systemd/system/nginx.service.d/kxed.conf
sudo systemctl daemon-reload
sudo nginx -t
sudo systemctl enable nginx
sudo systemctl reload-or-restart nginx
```

公网端口是 `80/tcp`、`9443/tcp`、`9444/udp`；应用 upstream 是 loopback `8080/tcp`、`19443/tcp`、`19444/udp`。公开 `/metrics` 固定返回 404，主机 Prometheus agent 从 `http://127.0.0.1:9090/metrics` 抓取。示例 NGINX 配置是明文 HTTP 和 L4 passthrough。生产 HTTP TLS 在 NGINX 或上游 LB 终止，或按 [进程内 TLS](../README.md#进程内-tls) 由应用自己终止；业务 TCP、UDP 的机密性和认证由业务协议或前置 L4 TLS 设施提供。

NGINX stream 官方文档：

- https://nginx.org/en/docs/stream/ngx_stream_core_module.html
- https://nginx.org/en/docs/stream/ngx_stream_proxy_module.html

## Stock Caddy：HTTP 和 WebSocket

Stock Caddy 的 `reverse_proxy` 原生支持 WebSocket，但不提供通用 TCP/UDP L4 proxy。本目录不依赖第三方 Caddy module。Caddy route 对公开 `/metrics` 返回 404，把 `/readyz` 转到 loopback `9090`，监控仍直接抓 loopback 运维端口。`CADDY_SITE_ADDRESS` 默认是可本地验证的 `http://localhost`；生产设为真实 DNS 名，例如 `api.example.com`，Caddy 会自动申请和续期 HTTPS 证书。全部 preset 共用 `caddy.env`。安装 Caddyfile、环境文件和 systemd drop-in 后执行：

```bash
sudo install -o root -g caddy -m 0640 deploy/ec2/caddy/caddy.env /etc/caddy/kxed.env
sudo install -o root -g root -m 0644 deploy/ec2/caddy/Caddyfile /etc/caddy/Caddyfile
sudo install -d -o root -g root -m 0755 /etc/systemd/system/caddy.service.d
sudo install -o root -g root -m 0644 deploy/ec2/caddy/kxed.conf /etc/systemd/system/caddy.service.d/kxed.conf
sudo systemctl daemon-reload
caddy validate --config deploy/ec2/caddy/Caddyfile --adapter caddyfile
sudo systemctl enable caddy
sudo systemctl reload-or-restart caddy
```

Caddyfile 的 `grace_period 15s` 与 Compose 相同，作用见 [Security 和退出](../compose/README.md#security-和退出)。stock `caddy.service` 的 `TimeoutStopSec=5s` 短于这个期限，drop-in `kxed.conf` 把它改为 `20s`，与应用的停止窗口相同，Caddy 因此在 systemd 发 SIGKILL 之前自行退出。

Caddy 对唯一的 upstream 既不做 `/readyz` 主动检查，也不做被动检查：Caddy 的被动检查把任何往返错误都计为失败，应用连接数达到上限后「接入即关」时，几次 EOF 就会摘掉唯一的 upstream，本机全部请求回 503；不摘时 loopback 上应用进程不在会立即拒绝连接，Caddy 直接回 502，应用回来后无需重启 Caddy。依赖断连时应用 readiness 转为 503，摘流交给 target group 按代理端口的 `/readyz` 完成；Caddy 若也按 readiness 摘掉唯一的 upstream，本机全部请求都返回 503，不依赖故障数据源的路由也一起失效。NGINX preset 同样不做健康判定：业务 upstream 只有一台 server，`/readyz` 用的 `kxed_ready` 只有 loopback `9090` 一台并设 `max_fails=0`，连接失败不把它判为不可用，否则重启期间的连接被拒会让应用就绪后 `/readyz` 继续回 502 至多 10s；两种入口行为一致。

Caddy systemd drop-in 同样固定 `LimitNOFILE=65536`，安装后用 `systemctl show caddy -p LimitNOFILE` 确认生效。

使用 `kxed-n1-caddy.env` 或 `kxed-caddy.env` 时，HTTP 只在 loopback 交给 Caddy，业务 TCP `9443/tcp` 和 UDP `9444/udp` 由应用直接监听实例网卡。多实例时把这两个端口放进 AWS Network Load Balancer 的 TCP、UDP target group。UDP target group 的健康检查必须使用 TCP、HTTP 或 HTTPS。`8080` 与 `9090` 只绑 loopback，NLB 访问不到；需要 readiness 摘流时用 Caddy 站点端口上的 `/readyz`，只检查端口存活时用业务 TCP `9443`。

Caddy WebSocket 行为见 https://caddyserver.com/docs/caddyfile/directives/reverse_proxy 。AWS NLB 的 TCP/UDP target group 见 https://docs.aws.amazon.com/elasticloadbalancing/latest/network/load-balancer-target-groups.html 。

## Security Group

N>1 应用实例的最小入站规则：

| 端口 | 协议 | 来源 | 用途 |
|---|---|---|---|
| `80` 或 `443` | TCP | ALB、NLB 或允许的客户端 CIDR | HTTP 和 WebSocket |
| `9443` | TCP | NLB security group 或允许的客户端 CIDR | 业务 TCP、UDP target 健康检查 |
| `9444` | UDP | NLB security group 或允许的客户端 CIDR | 业务 UDP |
| `7900` | TCP | kxed 实例 security group 自引用 | Fabric session |
| `7901` | UDP | kxed 实例 security group 自引用 | 成员 gossip |

N=1 环境文件不写 Fabric bind：进程只在回环的内核分配端口上监听，并用进程内随机生成的 key，同机其他进程无法入网，不创建这两条入站规则。N>1 的 `7900/7901` 不得对 `0.0.0.0/0` 开放。SSH 只允许管理网段；使用 SSM Session Manager 时不需要入站 SSH。NLB 是否保留客户端 IP 会改变 target security group 的来源匹配，按 target group 配置选择 NLB security group 引用或客户端 CIDR。AWS 规则语义见 https://docs.aws.amazon.com/vpc/latest/userguide/security-group-rules.html 。

## 上线验证

先在实例 loopback 验证应用，再验证公开 proxy。NGINX 和默认本地 Caddy 都监听 `80/tcp`，公开 `/metrics` 必须保持 404：

```bash
curl --fail http://127.0.0.1:9090/healthz
curl --fail http://127.0.0.1:9090/readyz
curl --fail --silent http://127.0.0.1:9090/metrics | grep '^kxed_fabric_live_nodes '
test "$(curl --silent --output /dev/null --write-out '%{http_code}' http://127.0.0.1/metrics)" = 404
sudo ss -lntup | grep -E ':(80|7900|7901|9090|9443|9444|19443|19444)[[:space:]]'
```

NGINX 形状应看到 public `80/9443/9444` 和 loopback `8080/9090/19443/19444`；Caddy 形状应看到 public `80/9443/9444` 和 loopback `8080/9090`。`7900/7901` 可以监听实例网卡，但必须由 Security Group 自引用规则证明只在同一应用执行面可达。target group 的 health check 使用代理端口上的 `/readyz`，不能用 `/healthz` 代替 readiness，代理把它转到 `9090`。承载 Resident 的实例在接管门控第一次放行前 `/readyz` 返回 503，正文原因行是 `reason: resident takeover pending`，启动后至少要过 gossip 汇合加一个接管跨度（默认 7.5s）才进入 target group，健康检查的 healthy 阈值与超时按这个下限留余量，合同见 [`docs/RESIDENT.md`](../../docs/RESIDENT.md)：

```bash
curl --fail http://127.0.0.1/readyz
```

## 内存上限

`kxed.service` 设置 `MemoryMax=512M`，进程超过它时被 cgroup OOM 杀掉，`Restart=on-failure` 随后重启它，不会拖垮同机的 NGINX、Caddy 与 SSH。512M 与 [`deploy/k8s/README.md`](../k8s/README.md) 的 `limits.memory: 512Mi` 同为示例起点，不由框架容量上限推导：N=1 preset 把所有执行面放在一个进程里，`tasks.concurrency` 与各 capability 的容量上限同时接近时合计会超过它。按压测得到的进程峰值 RSS 加余量修改 unit 里的值，并同步调整主机内存规划。修改后执行 `sudo systemctl daemon-reload && sudo systemctl restart kxed`。

已读入的 HTTP 请求体合计受 `server.http.max_in_flight_body_bytes` 约束，默认 64MiB，按 [Kubernetes 部署的内存公式](../k8s/README.md#内存上限) 计入 `MemoryMax`。调大 `server.http.max_body_bytes` 接收上传时按「并发上传数 × `max_body_bytes`」设置这项预算，并同步调大 `MemoryMax`。

## 存活探测与自动重启

配置错误不重启。`ExecStart` 是 `/bin/sh -c '<binary> config check && exec <binary>'`：预检与服务是同一个主进程，预检不通过或服务启动时发现配置错误，主进程的退出状态都是 78（含义见[配置预检](../../docs/CONFIGURATION.md#配置预检)），`RestartPreventExitStatus=78` 让 systemd 把 unit 留在 failed，不每 2 秒重跑一遍预检。预检写成 `ExecStartPre` 时这条属性不起作用，systemd 只按主进程的退出码判断。改好配置后手动启动：

```bash
journalctl -u kxed -n 50          # 读 config check: FAIL 报告
sudo systemctl start kxed
```

其他非零退出码（崩溃、OOM、配置以外的启动失败）仍按 `Restart=on-failure` 在 2 秒后重启。78 不重启这一条的依据是 systemd 源码与手册，没有在 systemd 主机上运行过，见 [已知问题](../../docs/KNOWN-ISSUES.md#deploy-runtime)。

`Restart=on-failure` 只处理进程退出。进程卡死但不退出时，systemd 看不到异常，N=1 也没有其他节点接管。应用不实现 sd_notify，`WatchdogSec` 无从收到心跳，设置后 systemd 会在超时后杀掉健康的进程，所以 `kxed.service` 不设它。存活探测改由独立的 `kxed-liveness.timer` 与 `kxed-liveness.service` 承担：

- timer 开机 90s 后首次触发，之后每次探测结束 15s 再触发。
- [`kxed-liveness.sh`](kxed-liveness.sh) 在 `kxed.service` 处于 active 且已运行满 60s 时，向 `/healthz` 请求，单次超时 3s，共 3 次尝试。3 次都失败就执行 `systemctl --job-mode=fail try-restart kxed.service`：探测期间运维已停止 unit 时不会把它重新拉起，排队中的 stop 也不会被重启取消，这时脚本以非零码结束并在 journal 留下记录。启动后的 60s 内不探测，避免慢启动被反复重启。
- 探测地址取 `/etc/kxed/kxed.env` 里的 `KXED__SERVER__MANAGEMENT__BIND`，全部 preset 都是 `127.0.0.1:9090`；变量缺失时脚本报错退出，不改探业务端口。
- 只探测 `/healthz`，不探测 `/readyz`：依赖故障或放置面降级会让 readiness 变 503，重启进程不能修复它们。

从故障到重启的上限约为 15s 探测间隔加 3 次尝试的 12s，再加 `TimeoutStopSec=20s`。脚本本身不在 `kxed.sha256` 的覆盖范围内，与 unit 一起作为 release artifact 安装：

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-liveness.sh /opt/kxed/bin/
sudo install -o root -g root -m 0644 deploy/ec2/kxed-liveness.service deploy/ec2/kxed-liveness.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now kxed-liveness.timer
systemctl list-timers kxed-liveness.timer
journalctl -u kxed-liveness --since "10 minutes ago"
```

验证重启路径时，用 `sudo kill -STOP $(systemctl show kxed -p MainPID --value)` 冻结进程，约 30s 内 `journalctl -u kxed-liveness` 出现 `restarting kxed.service`，`systemctl show kxed -p NRestarts` 不变（手动 restart 不计入 `Restart=` 的次数），新 MainPID 与冻结前不同。主机层面的 `up{job="kxed"} == 0` 告警见 [`deploy/observability/README.md`](../observability/README.md)，它覆盖重启失败或主机整体不可达。

## 执行运维命令

`kxed.service` 的环境来自 `EnvironmentFile=/etc/kxed/kxed.env`，工作目录是 `/var/lib/kxed`，运行用户是 `kxed`。ssh 登录后直接执行 `/opt/kxed/bin/kxed-example-full-backend task dead list` 时这三项都没有：`KXED_ENV` 与 `KXED_CONFIG_DIR` 没设，命令按缺省环境在当前目录找配置，读不到 unit 用的配置与 Task 存储。[`kxed-command.sh`](kxed-command.sh) 用 `systemd-run` 带上这三项再执行命令。命令进程用服务的凭据连接同一批存储，脚本因此把 unit 的沙箱属性（`NoNewPrivileges`、`ProtectSystem=strict`、`UMask=0027` 等）与 `StateDirectory` 一并带上，`deploy-static` 核对两处逐项相同。随 binary 安装一次：

```bash
sudo install -o root -g root -m 0755 deploy/ec2/kxed-command.sh /opt/kxed/bin/
```

之后每条命令都经它执行，参数原样传给 binary，退出码与 stdout、stderr 原样返回：

```bash
sudo /opt/kxed/bin/kxed-command.sh about
sudo /opt/kxed/bin/kxed-command.sh task dead list --json
sudo /opt/kxed/bin/kxed-command.sh cron list
sudo /opt/kxed/bin/kxed-command.sh stat --remote
```

`about` 显示命令进程读到的环境名与 Task 存储后端，先用它确认读的是 production。命令进程不领取 Task、不加入集群，服务运行期间可以执行；它与服务各有一份进程，占用的内存不计入 unit 的 `MemoryMax`。终端里执行破坏性命令会确认一次，脚本与 cron 里带 `--force`。

脚本同时带 `systemd-run` 的 `--pty` 与 `--pipe`：stdin、stdout、stderr 全是终端时命令在伪终端上运行，`fly user create`、`fly user password` 的密码提示与 `fly totp import` 的密钥提示在这个伪终端上关回显，这时 stdout 与 stderr 都写到这个终端；提示读 stdin、写 stderr，不另外打开控制终端；有任何一个被重定向或接了管道时三者原样继承，`--json | jq` 与 `< password.txt` 照常工作，密码从 stdin 的第一行读。这一行为取自 `systemd-run` 手册，在 systemd 主机上的实测登记在 [已知问题](../../docs/KNOWN-ISSUES.md#deploy-runtime)；终端上的提示打不开时改用 stdin 重定向加 `--force`。命令清单见 [运维命令](../../docs/guide/09-commands.md#内建命令)。

## 发布和退出

发布 app 或 public 实例时，先从所有 target group 注销目标并等待 AWS 把目标置为 draining，确认不再接收新请求后再停止进程。需要保留活动 UDP reply 映射时，等待时间至少覆盖 NGINX 的 60s UDP timeout。background 不在公网 target group，可直接进入进程退出流程。systemd 发送 SIGTERM，应用关闭 admission，先 drain Plugin 与 Task graph，再关闭 Fabric session；EC2 部署使用持久 Task 存储，停机不把持久任务写成 `Cancelled`：未完成记录和未到期的定时项保留在存储中，由重启后的进程或其他实例接管，不做跨进程 handoff。`TimeoutStopSec=20s` 覆盖内部最坏停机时间并留有余量，构成见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)。只有进程正常退出后才能终止EC2：

```bash
sudo systemctl stop kxed
systemctl is-active kxed || true
systemctl show kxed -p Result -p ExecMainStatus
journalctl -u kxed --since "10 minutes ago"
```

app 部署建议 3 个实例、quorum 2：停一个实例后剩余 2 个仍达到 quorum，Resident 放置面不 degraded。只有 2 个实例且 quorum 2 时，停一个实例会使剩余实例的放置面低于 quorum，超过 30 秒后它的 `/readyz` 返回 503。这段窗口持续到被停的实例重新加入，期间该进程的 Resident 调用返回 `Unavailable`，target group 会把它摘除。只能用 2 个实例时，先接受这个窗口并在低峰执行，或临时把保留实例切到 N=1 preset。split 是 4 个实例、quorum 3，一次只能停一个实例，等它重新加入后再停下一个。

## 回到 N=1

N=1 rollback 只缩小执行面，不切换 binary、业务 API 或 feature；回退到上一版 binary 见 [`deploy/README.md`](../README.md#数据层运维)。目标状态是一个使用默认 capability 的 app 实例、`KXED__FABRIC__SEEDS=` 为空、没有仍运行的 peer：

1. 确认保留实例使用原 Task 数据源与 namespace，并支持存储中尚未完成的任务版本。Task、Cron 与 MapReduce 状态保存在共享数据库；租约到期后接管遵循至少一次执行，业务副作用仍需要幂等。业务数据库提交与 Task 提交之间需要原子性时使用 outbox。
2. 从 target group 注销全部实例并等待 draining；选择一个保留实例，停止其余 app、public 和 background 进程，并从 seed DNS 中移除这些 peer。
3. 在保留实例安装与入口匹配的 `kxed-n1-nginx.env` 或 `kxed-n1-caddy.env`。它们依赖默认 capability，使用 loopback Fabric 和空 seeds；split 不能只保留 public 或 background，必须转换为普通 app preset。
4. 重启保留实例，确认 readiness、成员数和 session 数后再把它注册回 target group。

```bash
sudo systemctl restart kxed
curl --fail http://127.0.0.1:9090/readyz
curl --fail http://127.0.0.1:9090/metrics | grep '^kxed_fabric_live_nodes 1$'
curl --fail http://127.0.0.1:9090/metrics | grep '^kxed_fabric_sessions 0$'
```

扩回 N>1 时再恢复私网 seed 记录和非空 `KXED__FABRIC__SEEDS`，启动其他相同 binary，并等待所有实例成员视图收敛后加入 target group。N>1 env 文件只写 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`，取值是同一执行面的稳态实例总数：`kxed-nginx.env`、`kxed-caddy.env` 为 `3`，`kxed-public-*.env` 与 `kxed-background.env` 为 `4`。放置 quorum 由它推出（`expected_nodes / 2 + 1`），分别是 `2` 与 `3`：3 个 app 实例可容忍停一个，2 个实例没有余量；public 与 background 合计 4 到 5 个实例。实例数变化时只改这一个值；`ec2-env-contract` 要求设置了 seeds 的 preset 写出它，显式写出 `KXED__FABRIC__PLACEMENT__QUORUM` 时仍要求 `2 × quorum > expected_nodes >= quorum`。quorum 大于实际实例数时 Resident 放置视图 degraded。持久 Task 与 Cron 使用数据库事务和租约，不依赖该 quorum。preset 不写显式的 `fabric.node_id` 与 `fabric.generation`：实例替换后没有稳定身份，也没有严格递增的 generation 来源，每次启动生成新 identity 是正确语义，`kxed_placement_unstable_identity` 为 1 是预期内的。

配置和入口静态校验由 `tests/deploy/static.sh` 执行。Prometheus 抓取、告警规则和处置合同见 [`deploy/observability`](../observability/README.md)。

构建 full-backend image 后，可以真实并行启动应用与 NGINX、stock Caddy，验证 HTTP、WebSocket、TCP、UDP request/reply 与 UDP Presence push、Task push、result dispatch、公开 metrics 拒绝、端口所有权、split public 经代理的 `/readyz` 和 SIGTERM：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/ec2-proxy-smoke.sh
```
