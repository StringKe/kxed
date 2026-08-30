# Full backend

一个二进制覆盖 kxed 的完整产品表面：

- HTTP 路由和 JSON extractor
- WebSocket bind、join、push、broadcast
- `u32le` length-prefix 业务 TCP
- 业务 UDP request/reply
- `#[task]` 的 Normal、Map、MapReduce 与 Now、At、After、Cron
- 有界 Map/MapReduce child 与按序 reduce
- `#[event]` 和每进程 `#[on]`
- `#[local]` 显式本机 handler
- `ConfigRepository`、Security、Session、Cache、SeaORM 和可选 Redis plugin
- 应用指标追加到核心 `/metrics`

这个普通示例选择只依赖便利 facade crate `kxed`；tokio、axum、serde 和 metrics 均通过 facade 使用。这不限制其他应用直接组合 capability 或 plugin crates。

## 配置

`ConfigLoader` 统一加载 `config/*.toml`、`config/environments/{KXED_ENV}`、`.env`、`.env.{KXED_ENV}` 和 `KXED__...` process environment。示例以自身目录作为配置根，所以可从 workspace 任意目录启动。local 配置使用 signed cookie、容量受限的 memory session 和 SQLite memory database，不需要外部服务。

`KXED_ENV=external` 切换到 Redis session 和外部 database。external overlay 将 database URL、Redis URL 和 signed-cookie key 留空，缺少 secret 时启动失败。调用方必须注入以下配置：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64="${SESSION_KEY_BASE64:?SESSION_KEY_BASE64 is required}" \
  cargo run --locked -p kxed-example-full-backend
```

这些值由 secret 管理设施提供。local 配置中的固定 key 只保护本机示例 cookie，不是部署 secret。

## 运行

```bash
cargo run --locked -p kxed-example-full-backend
```

HTTP 验证：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail -c /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail -b /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"login"}' \
  http://127.0.0.1:8080/audit
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":" monthly report "}' \
  http://127.0.0.1:8080/compute
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  http://127.0.0.1:8080/jobs/alice
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  'http://127.0.0.1:8080/jobs/alice?delay_ms=500'
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"hello alice"}' \
  http://127.0.0.1:8080/push/alice
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' \
  http://127.0.0.1:8080/broadcast/lobby
```

WebSocket endpoint 是 `ws://127.0.0.1:8080/ws`。第一帧发送 `{"text":"alice"}` 完成 uid bind 并加入 `lobby`；后续同结构消息 broadcast 到所有已加入的连接。

`/compute` 接受最多 4096 个 Unicode character，把输入拆成至少 64 个 partition，以 `max_in_flight = 32` 有界执行 `#[dispatch]` mapper，再按输入顺序 reduce。响应 body 保持规范化文本，`x-kxed-mapper-pids` header 给出实际参与 mapper 的不同 OS PID 数，不暴露 Fabric NodeId。`/jobs/{uid}` 缺省即时排队；`delay_ms=0..60000` 使用一次延时调度并在接纳后返回 `scheduled`。

Cron schedule 通过 `TaskService::schedule_cron` 接纳；失败不会被吞掉。框架不自动重试，业务可用 occurrence 作为幂等键决定补偿。`/metrics` 还包含 `full_backend_audit_events_total`。

HTTP handler 把 `Reject` 转成 `AppErr`，因此过载、关闭、无路由和 payload 超限使用框架定义的 503、404 或 413，而不是返回伪成功的 200 文本。Path、WebSocket login 和 TCP login 中已经拥有的 `String` 或 `Bytes` 直接移入 `Uid`；只有 UDP bind 与 reply 同时持有同一 payload 时执行一次 O(1) `Bytes` clone，不复制业务 body。

业务 TCP 默认监听 `127.0.0.1:9443`。每帧为 `u32le length + payload`，第一帧 payload 是 uid，后续帧原样 echo。业务 UDP 默认监听 `127.0.0.1:9444`，数据报 payload 是 uid；handler 把来源地址绑定到该 uid 后原样 reply，因此 `/push/{uid}` 也能写回该活动 UDP mapping。

## Docker

build context 必须是仓库根目录，以便 Cargo workspace path dependency 可见：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
docker run --rm \
  -p 8080:8080 \
  -p 9443:9443 \
  -p 9444:9444/udp \
  kxed-full-backend:local
```

image 默认只把公网协议绑定到 `0.0.0.0`，Fabric 仍使用回环默认值，因此单容器可直接作为 N=1 backend。多实例部署必须按 [`deploy/ec2`](../../deploy/ec2/README.md) 或 [`deploy/k8s`](../../deploy/k8s/README.md) 设置私网 Fabric bind、advertise 和 seed。

`kxed-full-backend:local` 只用于本机验证。推送到 registry 后，生产 Kubernetes workload 必须引用 registry 返回的 `@sha256:` digest；具体命令和验证见 Kubernetes 部署文档。

仓库提供同一 image 的全协议和 SIGTERM 冒烟：

```bash
tests/deploy/container-smoke.sh
```
