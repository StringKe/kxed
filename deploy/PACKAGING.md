# 打包自有应用

把 Rust 应用打成生产镜像前，先在本机启动一次，用容器内的 `curl` 检查 `9090/readyz`。若只想试运行示例，按 [Compose](compose/README.md#启动) 操作。

## 准备构建目录

1. 把 [Dockerfile](template/Dockerfile) 和 [.dockerignore](template/.dockerignore) 复制到应用仓库根目录。全文替换 `my-app` 为实际二进制名。
2. 提交 `Cargo.lock`，确保 `cargo build --locked` 能运行。创建 `config/`，可以只放 `.gitkeep`。
3. `COPY config /etc/kxed` 只复制基础配置。密钥、数据库地址和 Fabric PSK 在部署时注入。`.dockerignore` 排除本地配置、SQLite 文件、`.env*`、`target/` 与 `.git`。
4. 模板以 `10001:10001` 用户运行，工作目录为 `/var/lib/kxed`。确认挂载数据卷后仍可写入该目录。

## 选择安全配置

### 最短路径：注册了 SecurityPlugin

将模板末尾的构建预检改成以下命令。构建时用 `peer`，实际部署按[代理拓扑](README.md#来源地址与限流)选择策略。

```dockerfile
RUN KXED__SECURITY__TRUSTED_PROXY__POLICY=peer /usr/local/bin/my-app config check
```

本机直连时传入以下参数。

```bash
security_setting=KXED__SECURITY__TRUSTED_PROXY__POLICY=peer
```

### 最短路径：不注册 SecurityPlugin

仅适用于不使用 Cookie 会话或已自行处理 CSRF 和 Origin 校验的应用。保留模板里的预检命令，运行时[显式放行](../SECURITY.md)。

```bash
security_setting=KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true
```

### 构建期预检与启动时预检

模板在 `USER 10001:10001` 下执行 [`config check`](../docs/reference/CONFIGURATION.md#配置预检)。检查静态文件、`livecell.assets.*`、`i18n.dir` 和证书的读权限。插件可能还要求 `database.url`、`object_store.s3.bucket` 等[配置项](../docs/reference/CONFIGURATION.md#不在预检范围的项)。

必填项只有部署时才可用时，移除 `RUN ... config check`，改在每次启动服务前执行预检。可参考 [entrypoint.sh](../examples/full-backend/entrypoint.sh) 或 [systemd 单元](ec2/kxed.service)。预检失败时停止启动。

## 构建、运行和验证

在同一个终端中先选好 `security_setting`。下面的端口只映射到本机。`KXED_REVISION` 供 `kxed_build_info` 和 `KxedBuildRevisionMismatch` 识别版本。

```bash
docker build --build-arg KXED_REVISION="$(git rev-parse HEAD)" -t my-app:local .
docker run --detach --name my-app -p 127.0.0.1:8080:8080 \
  --env "${security_setting:?请选择安全配置}" my-app:local
docker exec my-app curl --retry 10 --retry-connrefused --retry-delay 1 \
  --fail --silent --show-error http://127.0.0.1:9090/readyz
```

成功时就绪探针返回 HTTP 200。再从 `http://127.0.0.1:8080` 访问应用自己的业务路由。失败时查看 `docker logs my-app`，修改配置后重新创建容器。

| 报错或现象 | 处理 |
| --- | --- |
| `security.trusted_proxy.policy is unset` | 已注册 `SecurityPlugin`。同时核对预检前缀和运行时策略，策略不要固化到镜像 |
| `have no ConfigSection` 或 `this App does not register` | 检查编译的 feature 及注册的插件，移除未使用的配置段 |
| `config environment "production" selected but ... does not exist` | 恢复 `/etc/kxed/environments/production/` 或 `.env.production`。模板自动建空目录，挂载卷可能遮住它 |
| 配置检查通过，容器退出 | 检查运行时密钥、外部资源和卷权限。构建时的 `RUN` 环境变量不会传给容器 |

在 kxed 仓库用 `cargo xtask release --only deploy-template` 验证两种安全配置。构建缓存见 [Rust 容器构建](https://docs.docker.com/guides/rust/)和 [Docker 缓存](https://docs.docker.com/build/cache/optimize/)。

### 用同一个镜像拆分进程

对于同时包含 HTTP 与 Task 的应用，可以在部署清单中给不同实例传入 `KXED__SERVER__ROLE=web` 和 `KXED__SERVER__ROLE=worker`。先核对[角色与能力开关](README.md#角色与实际监听)，再为每种实例分别运行 `config check`。任务执行与调度均关闭时，还要核对 Resident 承载配置。

构建阶段的预检看不到部署时挂载的文件。最终验收应在容器内确认 `KXED_ENV`、配置目录和运行用户，再从对应地址访问一个业务入口。对只有任务的 worker，提交一条可识别的测试任务，核对领取节点、最终状态和业务结果。

## 同源托管 Vite SPA 产物

启用 `static-files`，保持 Vite 的 `base = "/"`。取消 [Dockerfile](template/Dockerfile) 中 Node 构建阶段的注释。

```dockerfile
FROM node:22-bookworm-slim AS web
WORKDIR /app/web
COPY web/package*.json ./
RUN npm ci
COPY web ./
RUN npm run build
```

在运行阶段、预检步骤之前复制产物并指定路径。

```dockerfile
COPY --from=web /app/web/dist /srv/web
ENV KXED__STATIC_FILES__SPA__DIR=/srv/web
```

- 确认 `10001:10001` 可读 `/srv/web/index.html`。`static_files.spa.index` 不存在或与自定义 `fallback` 冲突会导致预检失败。
- `/assets/*` 默认缓存一年并标记 `immutable`。其余文件为 `no-cache`，带内容哈希 ETag。SPA CSP 禁止 `unsafe-inline`，API 防护与探针路径保持原样。
- 各副本用同一份 `dist`。滚动期间保留上一版 `assets/` 或使用 CDN，避免旧页签请求返回 404。见 [Vite 集成](../docs/guide/31-frontend-vite.md)。

## 改造清单

通用模板只包含核心配置。按需叠加实际插件，参考 [Compose 示例](compose/n1/full-backend.yaml) 与 [Kubernetes 组件](k8s/full-backend/)。

| 核对项 | Compose（`compose/n1/compose.yaml`） | Kubernetes（`k8s/template`） |
| --- | --- | --- |
| image | 启动前设置 `KXED_IMAGE` | 在 overlay 用 `kustomize edit set image kxed-app=<registry>/<name>@sha256:<digest>` 替换占位 `kxed-app:local` |
| selector 标签 | 不涉及 | 单应用可保留 `kxed-app`；同 namespace 多应用时在 `labels` 设 `includeSelectors: true` 改为独立应用名 |
| 名字与命名空间 | `docker compose --project-name my-app` | 修改 `namespace`、`namePrefix`，同步更新 `KXED__FABRIC__SEEDS`、`KXED__TASKS__STORAGE__NAMESPACE` 与 `KXED__FABRIC__CLUSTER__ID` |
| 配置目录 | 沿用模板 `/etc/kxed` 与 `environments/production/` | `kxed-resources` Secret 挂至 `/etc/kxed/environments/production`（仅放入实际用到的插件配置文件） |
| 数据目录与 Task 存储 | 命名卷挂 `/var/lib/kxed`（默认 SQLite），共享库在 override 覆盖 `KXED__TASKS__STORAGE__URL` | 从 `kxed-task-storage` Secret 的 `url` 读取全副本共享数据库地址 |
| 进程内状态 | 单实例无 seeds 且未开 `discovery.mode`，无需改动 | 模板为 3 副本且仅声明 `cache`；注册 `SecurityPlugin` 或 `SessionPlugin` 时必须按下文二选一配置，否则 Pod 反复重启 |
| `security.trusted_proxy.policy` | 注册 `SecurityPlugin` 时在 override 必填 `peer` 或 `forwarded_headers` | 注册 `SecurityPlugin` 时在自有 component 必填 `peer` 或 `forwarded_headers` |
| 不注册 SecurityPlugin | 无 cookie 会话应用在 override 显式设 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY: "true"` | 同条件应用在自有 component 追加 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` |
| 自有必填项与具名监听 | 在 override 追加 `environment` 与 `ports`（参考 `compose/n1/full-backend.yaml`） | 在 component 追加 env、`containerPort`、Service 及整条 `kxed-ingress` 规则（参考 `k8s/full-backend`） |

### 多副本共享状态

- **共享存储**。启用 `cluster-backends` 或对应的 `*-redis`，注册 `RedisPlugin`。在 `kxed-resources` 的 `redis.toml` 填入 `url`，把已使用的 `session.backend`、`cache.backend`、`security.rate_limit.backend` 设为 `"redis"`。会话也可以复用 SQL。
- **各进程独立保存**。确认可接受独立计数和会话后，设置 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache,rate_limit`。使用本机会话需追加 `session`。本机限流触发 `KxedSecurityRateLimitProcessLocal`。见[多实例配置](README.md#n1-preset-的共同取值)。

### 按目标环境调整

Compose 用 `docker compose --project-name my-app -f deploy/compose/n1/compose.yaml -f compose.my-app.yaml up` 叠加配置。

Kubernetes 同步替换选择器、成员 DNS 和集群标识。用 JSON patch `op: add` 追加完整的 TCP/UDP 入站规则。现有规则的 `ports` 列表留空会放行所有端口。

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

EC2 同步修改 `kxed.service` 和 `kxed-command.sh` 中的路径和沙箱参数。按需删除 `LISTENERS__MAIN__BIND` 与对应的 9443/9444 代理规则，修改 `KXED__FABRIC__CLUSTER__ID` 和 `tasks.toml` 的 `namespace`。未注册安全插件时移除对应策略。

## 上线前检查

在应用仓库选用目标环境对应的命令。退出码为 0 后再发布，生产清单使用仓库返回的 `@sha256:` 摘要。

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
