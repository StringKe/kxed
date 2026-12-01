<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/banner-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/banner-light.svg">
    <img alt="kxed：一份代码，一个 binary，从单机到多实例集群" src="docs/brand/banner-light.svg" width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://kxed.dev">官网</a> |
  <a href="https://kxed.dev/docs">在线文档</a> |
  <a href="https://kxed.dev/examples">交互示例</a> |
  <a href="https://crates.io/crates/kxed">crates.io</a>
</p>

# kxed

kxed 是面向业务交付的全栈 Rust 后端框架：写一份 Rust 代码，编译成一个独立可执行文件，既能零外部依赖单实例运行，也能原样启动多个实例组成无中心对等集群。

用 `#[query]`、`#[mutation]` 与 `#[subscription]` 声明一套强类型业务契约，即可同时暴露标准 REST 路由、`POST /_rpc/{name}`、WebSocket 多路复用实时流、JSON-RPC 2.0、服务端驱动交互界面（Livecell / SDUI / Fly）、桌面端（Tauri）与 AI 工具服务（MCP 含后台治理模式）。

> [!IMPORTANT]
> **Alpha 预发布声明（`0.0.5-alpha`）**：kxed 版本与发布体系支持 `0.0.x-alpha` -> `0.0.x-beta` -> `0.0.x` 正式版三档演进（第 1 位大版本、第 2 位小版本当前均为 `0`，第 3 位为日常发布递增序号及阶段后缀）。当前处于 Alpha 阶段（`0.0.5-alpha`，后续日常发版依次递增为 `0.0.5-alpha`、`0.0.5-alpha`），发布门禁锁定仅放行 `0.0.x-alpha` 预发布版，不发布正式版；公开 API、配置项与内部集群协议在 Alpha 迭代间可能调整，接入时请固定版本号并查阅 [变更记录](CHANGELOG.md) 与 [发布流程](docs/RELEASING.md)。

```mermaid
flowchart LR
    code["一份 Rust 业务代码"] --> build["cargo build"] --> bin["单个可执行文件"]
    bin --> single["启动 1 个实例：零外部依赖单机服务"]
    bin --> multi["启动 N 个实例：按环境选择组网方式（multicast / storage / seeds）"]
```

## 快速开始

### 第 1 步：创建工程并添加依赖

安装 Rust `1.98.1`（或更新稳定版）后，新建项目并通过 crates.io 引入 `kxed`（运行 `cargo add kxed@0.0.5-alpha`，或直接编辑 `Cargo.toml`）：

```toml
[package]
name = "my-backend"
version = "0.0.5-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.5-alpha"
```

### 第 2 步：编写双模业务服务 `src/main.rs`

`kxed::prelude::*` 已内置 `Validate` 参数校验与 `ToSchema` 文档模型派生。下面的服务在 30 行内声明一个查询与一个写操作，自动同时挂载标准 REST 路由与 `/_rpc` 端点：

```rust
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateNote {
    #[garde(length(chars, min = 1, max = 80))]
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Note {
    pub id: i64,
    pub title: String,
}

#[query(name = "notes.featured", public, get = "/")]
async fn featured_note(_ctx: &AppCtx) -> Result<Note, AppErr> {
    Ok(Note { id: 1, title: "hello kxed".into() })
}

#[mutation(name = "notes.create", public, post = "/notes", status = 201)]
async fn create_note(_ctx: &AppCtx, input: CreateNote) -> Result<Note, AppErr> {
    Ok(Note { id: 2, title: input.title })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

### 第 3 步：启动并验证双模接口

启动本地服务（默认监听 `127.0.0.1:8080`，自带 `/healthz` 与 `/readyz` 探针）：

```bash
cargo run
```

另开终端分别通过 REST 路由与统一 `/_rpc` 入口调用同一组函数：

```bash
# 1. 调用 REST 读接口（返回 200 OK 与 JSON）
curl http://127.0.0.1:8080/

# 2. 调用 REST 写接口（返回 201 Created 与新建记录）
curl -i -X POST http://127.0.0.1:8080/notes -H 'content-type: application/json' -d '{"title":"first"}'

# 3. 调用统一 RPC 入口（空标题自动触发 Validate 拦截，返回 422）
curl -i -X POST http://127.0.0.1:8080/_rpc/notes.create -H 'content-type: application/json' -d '{"title":""}'
```

按需选入数据库、认证、安全防护或管理后台等官方插件时，在 `Cargo.toml` 开启对应 feature 并在 `App` 注册即可：

```toml
[dependencies]
kxed = { version = "0.0.5-alpha", features = ["security", "auth", "session", "seaorm-postgres", "livecell-fly"] }
```

## 核心能力一览

| 能力领域 | 核心特性与解决的问题 | 深入阅读 |
| --- | --- | --- |
| 双模 Procedure 与多端客户端 | 用 `#[query]`、`#[mutation]`、`#[subscription]` 编写强类型函数（支持 `group`、`risk`、`dry_run` 契约治理），经固定 8 步安全流水线同时服务 REST、`/_rpc`、`/_rpc/ws`、JSON-RPC 2.0、Tauri、gRPC 与 MCP 治理模式，一键导出 OpenAPI 3.1 / AsyncAPI 3 及 TS、Java 21、PHP 8.2 客户端 | [Procedure 指南](docs/PROCEDURE.md)、[入门教程](docs/guide/02-procedures.md) |
| 原生多协议路由（HTTP / WS / TCP / UDP） | 原生支持 HTTP/1、HTTP/2、热重载 TLS、按域名隔离路由树（`Router::host` / `host_from_config`）、全双工 WebSocket、自定义分帧业务 TCP、防反射放大 UDP、`.proto` gRPC、流式 Multipart 上传与第三方 Webhook 原始字节验签 | [HTTP 参考](docs/HTTP.md)、[WebSocket 参考](docs/WEBSOCKET.md) |
| 持久 Task / Cron / Event 与算力派发 | 支持即时、延时、日历 Cron 与 `Map` / `MapReduce` 分片任务，提供 SQL 业务事务同提交 `.within(&txn)`、退避重试与死信重放；内置本机、全节点与 `durable` 领域事件及 `#[dispatch]` 跨节点计算派发 | [Task 说明](crates/runtime/docs/TASK.md)、[事件教程](docs/guide/12-events.md) |
| 单实例有状态 Resident 与在线 Presence | `#[resident]` 按房间号、对局或账户 ID 在全集群定位唯一内存实例串行处理消息，内置 HRW 一致性哈希放置、多数派接管门控与外部存储 `fence`；Presence 提供全集群在线定位、单播 `push` 与房间 `broadcast` | [Resident 合同](crates/runtime/docs/RESIDENT.md)、[内置能力总览](crates/runtime/README.md) |
| 多实例集群组网 Fabric | 单机代码零改动横向扩容至最多 32 个活实例，按环境选择 `multicast`（本机/局域网加密组播）、`storage`（云 VPC 共享 SQL/Redis 控制表）或 `seeds`（K8s/固定种子）组网，节点间全程经 Noise 握手与 AES-256-GCM 加密通信 | [运行模型](docs/MODEL.md)、[扩容指南](docs/SCALING.md) |
| 服务端驱动 UI（Livecell / SDUI）与 Fly 后台 | 纯服务端 Rust 编写实时局部更新页面，内置声明式表单、数据表格、统计图表（含漏斗与热力图）、`JsIsland` 前端孤岛桥接与双主题令牌系统；Fly 提供多租户 RBAC、TOTP 登录、个人 API Token 自助页与可插拔 CSV/XLSX 导入导出，无需前端打包工具链 | [Livecell](crates/livecell/README.md)、[SDUI](crates/livecell/docs/SDUI.md)、[Fly 后台](crates/livecell/docs/FLY.md) |
| 前后端分离、Vite 集成与前端游戏框架 | `./app vite plugin` 导出与二进制版本绑定的单文件 Vite 插件，同源代理 `/_rpc` 零安全放宽并离线同步 TS 客户端，生产用 `static_files.spa` 同源托管；配套 `@stringke/game-framework-{core,pixi,web}`（GitHub Packages `@stringke`），基于 SolidJS、PixiJS 8、Spine 4.2 与 GSAP 提供 60/90/120fps 单时钟渲染 | [Vite 集成教程](docs/guide/31-frontend-vite.md)、[Vite 插件参考](crates/plugins/docs/VITE.md)、[前端游戏框架](packages/game-framework-core/README.md) |
| 状态机、复式账本、增量预聚合与 Raft 共识 | 提供带守卫与幂等重放的持久化状态机、两阶段预留复式账本、基于 SeaORM 强类型派生宏的 5 分钟刻度增量预聚合引擎，以及内置 WAL 与快照的 Raft 复制状态机 | [状态机](docs/guide/26-state-machine.md)、[复式账本](docs/guide/27-ledger.md)、[增量预聚合](docs/guide/30-rollups.md)、[Raft 共识](docs/guide/28-consensus.md) |
| 通用工具库 `kxed-utils` 与 36 个官方插件 | `kxed-utils` 提供零运行时依赖的编码、压缩、加解密、ID、LRU/图算法、重试与脱敏能力；通过 Cargo `features` 按需选入 Security、Auth、Authz、Session、SeaORM、Redis、Cache、Search、Notify、Mail、Object Store、HTTP Client、Spreadsheet、Rollups、Device、Batch Ingest、RPC-JSONRPC、i18n、Settings、Features、IP、Draw 等 36 个插件 | [通用工具库](crates/utils/README.md)、[官方插件总表](crates/plugins/docs/README.md)、[Plugin 开发](crates/core/docs/PLUGIN.md) |
| 内置运维与 AI 自省 CLI | 编译产物自带 `routes`、`rpc list/describe`、`config check`、`migrate`、`task dead` 等运维子命令；`ai create`、`ai describe --json` 与 `InspectPlugin` MCP 接口直接向 AI 编码代理输出项目契约与慢 SQL 诊断；`TestApp` 免外部端口完成全栈集成测试 | [运维命令与 AI 自省](docs/guide/04-commands.md)、[测试工具](crates/kxed/src/testing/README.md) |

编译产出的应用二进制常用内建命令速查：

| 命令 | 用途 |
| --- | --- |
| `cargo run -- --help` | 列出应用内置与自定义的全部 CLI 子命令 |
| `cargo run -- routes` | 列出全部 HTTP、REST 投影与 WebSocket 路由表 |
| `cargo run -- rpc list` | 列出已注册的 Procedure 名称、方法与权限要求 |
| `cargo run -- config check` | 执行启动前配置合法性、未认领配置段与路由冲突预检（见 [配置预检](docs/CONFIGURATION.md#配置预检)） |
| `cargo run -- ai create` | 按当前启用的 feature 与插件生成项目专属 `AGENTS.md` 开发规则 |
| `cargo run -- ai describe --json` | 导出全量路由、Procedure Schema、Task 与契约诊断供 AI 代理读取 |

## 从单实例扩到多实例集群

单实例业务代码无需改写即可横向扩容为多实例集群（单集群上限 32 个活实例），节点间经内置 Fabric 按所选组网方式互联、透明转发 Resident 与 Livecell 会话并协同消费共享队列：

```mermaid
%%{init: {"sequence": {"width": 104, "actorMargin": 24, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant C as 客户端
    participant A as 实例 A
    participant B as 实例 B（房间 owner）
    C->>A: POST /rooms/lobby/say
    Note over A: HRW 一致性哈希定位 lobby 归属 B
    A->>B: Fabric 加密内部转发
    Note over B: 唯一房间实例串行更新状态
    B-->>A: 返回处理结果
    A-->>C: 200 OK
```

多实例生产上线前只需完成三项配置核对：

1. **选择集群组网方式并配置私网密钥**：Fabric 离开回环地址监听时，必须配置至少 32 字节的共享密钥 `fabric.psk`，并按部署环境在 `fabric.discovery.mode` 中三选一（`"multicast"` 本机/局域网组播、`"storage"` 云 VPC 共享 SQL/Redis 控制表，或 `"seeds"` 搭配 `fabric.seeds` 用于 K8s / 固定种子，见 [Fabric 传输安全](crates/runtime/docs/FABRIC-TRANSPORT.md#安全与可观测性)）。
2. **切换共享数据后端**：将 Task 存储、Session、Cache、限流、认证存储、状态机、账本与对象存储指向共享 PostgreSQL / MySQL / TiDB、Redis 或 S3，未声明的进程内存储在集群启动预检时会被直接拦截（见 [扩容指南](docs/SCALING.md#进程内数据的判定)）。
3. **隔离运维端口与公网防线**：公网监听必须注册 `SecurityPlugin`、显式指定 `security.trusted_proxy.policy`，并独立配置 `server.management.bind` 隔离 `/metrics`、`/healthz` 与 `/readyz`（见 [安全说明](SECURITY.md) 与 [多实例集群教程](docs/guide/16-cluster.md)）。

## 仓库目录导览

| 目录 | 职责说明 | 索引入口 |
| --- | --- | --- |
| `crates/` | 9 个可发布核心与聚合包（连同 `third_party/` 共 13 个可发布包）：`duration`、`i18n`、`macros`、`utils`（`kxed-utils` 通用工具库）、`core`、`livecell`（引擎/SDUI/Fly）、`runtime`（6 大运行时能力）、`plugins`（36 个官方插件）与主包 `kxed` | [仓库布局](docs/LAYOUT.md)、[通用工具库](crates/utils/README.md)、[官方插件总表](crates/plugins/docs/README.md) |
| `third_party/` | 4 个第 0~1 层上游改名直接依赖发布包与本地补丁副本 | [上游副本说明](third_party/README.md) |
| `examples/` | 24 个可独立运行的完整示例工程（含官网 `examples/site`、`web-spa` 前后端分离、复式账本集群与多租户管理后台） | [示例总览](examples/README.md) |
| `packages/` | 通用前端游戏框架 `@stringke/game-framework-{core,pixi,web}`（经 GitHub Packages `@stringke` 发布），支持 Web、`kxed-tauri` 与移动端 | [core](packages/game-framework-core/README.md)、[pixi](packages/game-framework-pixi/README.md)、[web](packages/game-framework-web/README.md) |
| `deploy/` | Docker Compose、EC2 systemd、Kubernetes Kustomize 与 Prometheus + Grafana 生产编排模板 | [部署指南](deploy/README.md) |
| `desktop/` | Tauri 2 桌面端 IPC 桥接、系统钥匙串托管与内嵌进程运行时 `kxed-tauri` | [桌面端说明](desktop/README.md) |
| `benchmark/` | 单实例与多实例吞吐、延迟压测套件及集群故障注入门禁 | [性能验收](benchmark/README.md) |
| `docs/` | 32 篇渐进式上手教程（31 篇核心教程 + Fly 后台教程）、架构运行模型、API 规格合同、场景配方与运维手册 | [全仓文档索引](docs/README.md) |

## 在线体验与本地示例

官网 [https://kxed.dev](https://kxed.dev) 由本仓库 [`examples/site`](examples/site/README.md) 驱动，提供完整的 [在线文档](https://kxed.dev/docs) 与可实时点击交互的 [在线示例](https://kxed.dev/examples)。克隆本仓库后可直接运行内置示例工程：

```bash
git clone https://github.com/StringKe/kxed.git
cd kxed
cargo run --locked -p kxed-example-hello
```

| 代表性示例 | 演示内容 | 详情入口 |
| --- | --- | --- |
| `hello` | 十余行代码的最小 HTTP 服务与内置健康探针 | [examples/hello](examples/hello/README.md) |
| `rpc-clients` | 一套 Procedure 同时生成 OpenAPI 文档与 TypeScript、Java 21、PHP 8.2 客户端 | [examples/rpc-clients](examples/rpc-clients/README.md) |
| `web-spa` | kxed + Vite 单文件插件同源代理、自动同步 TS 类型与 `static_files.spa` 生产同源托管 | [examples/web-spa](examples/web-spa/README.md) |
| `full-backend` | 单二进制集成四大协议、持久队列、Resident 游戏房间与核心安全插件 | [examples/full-backend](examples/full-backend/README.md) |
| `full-admin` / `fly-tenant` | 纯服务端 Rust 构建的电商运营后台与多租户订单履约管理后台 | [full-admin](examples/full-admin/README.md)、[fly-tenant](examples/fly-tenant/README.md) |
| `livecell-cluster` / `procedure-cluster` | 双实例实时页面故障重挂、跨节点任务接管与有状态实体转发 | [livecell-cluster](examples/livecell-cluster/README.md)、[procedure-cluster](examples/procedure-cluster/README.md) |
| `consensus-ledger` | 基于 Raft 共识与复式账本插件构建的多节点分布式账本集群示例 | [examples/consensus-ledger](examples/consensus-ledger/README.md) |

## 文档导航

| 阅读目标 | 推荐入口 |
| --- | --- |
| 建立整体心智模型与能力选型 | [运行模型](docs/MODEL.md)、[Procedure 指南](docs/PROCEDURE.md)、[术语表](docs/GLOSSARY.md) |
| 从零动手搭建后端 API 或管理后台 | [上手教程（共 32 篇）](docs/guide/README.md)、[Fly 后台教程](crates/livecell/docs/FLY-GUIDE.md) |
| 日常开发速查配置项、配方与错误码 | [场景配方](docs/COOKBOOK.md)、[配置参考](docs/CONFIGURATION.md)、[产品规格](docs/SPEC.md) |
| 容器打包、多节点扩容、性能与排错 | [部署指南](deploy/README.md)、[扩容指南](docs/SCALING.md)、[当前性能结果](docs/PERFORMANCE.md)、[常见问题](docs/guide/troubleshooting.md) |

## 支持平台与范围边界

- **支持平台**：Linux（`x86_64`、`aarch64`）为一等生产部署平台，完整覆盖多实例集群与内核级故障注入验收；macOS 与 Linux 支持日常全量开发测试；Windows（`x86_64-pc-windows-msvc`）保障核心与桌面端编译检查通过。
- **架构边界**：单集群定位于不超过 32 个活实例的中等规模高内聚集群；内置认证聚焦用户名、密码、会话与 TOTP 两步验证（不含邮件找回与 OIDC 第三方跳转）；不支持 GraphQL 或普通内存 Event 历史回放（详见 [产品规格第 1.1 节](docs/SPEC.md#11-能力边界)）。

## 贡献、安全与开源许可

- **参与贡献与发布规范**：提交 Issue 或 Pull Request 前请阅读 [贡献指南](CONTRIBUTING.md)，三档版本演进模型与当前 `0.0.x-alpha` 发布门禁规则见 [发布流程](docs/RELEASING.md)。
- **安全漏洞报告**：请勿在公开 Issue 披露安全隐患，私密报告方式与安全防线说明见 [SECURITY.md](SECURITY.md)。
- **开源许可证**：本项目采用 MIT OR Apache-2.0 双重许可，详见 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)。
