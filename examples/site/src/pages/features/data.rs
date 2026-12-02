//! 首页核心能力交互走查台的数据定义：7 个 Tab 的文案、术语、跳转链接与示例代码片段。

const PROCEDURE: &str = "#[query(name = \"orders.get\", public, get = \"/api/orders/{id}\")]\nasync fn get_order(_ctx: &AppCtx, input: LookupOrder) -> Result<OrderView, AppErr> {\n    Ok(OrderView { id: input.id, sku: \"A-1\".into(), qty: 2 })\n}\n\n#[mutation(\n    name = \"orders.ship\",\n    role = \"admin\",\n    can = \"ship\",\n    post = \"/api/orders/{id}/ship\",\n    status = 204,\n)]\nasync fn ship_order(ctx: &AppCtx, found: Found<Entity>) -> Result<(), AppErr> {\n    orders::mark_shipped(ctx.db()?, found.id).await\n}";

const TASK: &str = "#[task(dead_letter, retry = \"at_least_once\")]\nimpl NormalTask for WordCount {\n    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {\n        u32::try_from(self.text.split_whitespace().count())\n            .map_err(|_| AppErr::unprocessable(\"text has too many words\"))\n    }\n}\n\nlet handle = ctx.submit(WordCount { text: request.text }).await?;\nlet words = handle.output().await?;";

const RESIDENT: &str = "#[resident(idle = \"5m\")]\npub struct Room { online: u32, messages: u64 }\n\n#[handles]\nimpl Handles<PostMessage> for Room {\n    type Reply = u64;\n    async fn handle(&mut self, msg: PostMessage, ctx: &ResidentCtx) -> Result<u64, AppErr> {\n        self.messages += 1;\n        let topic = format!(\"room.{}\", ctx.id());\n        ctx.broadcast(&topic, msg.into_event()).await?;\n        Ok(self.messages)\n    }\n}";

const VITE: &str = "// 1. 导出与当前二进制版本绑定的单文件插件：./app vite plugin web/kxed-vite.ts\n// 2. web/vite.config.ts：零安全放宽同源代理 /_rpc 与离线类型同步（支持非根 base）\nimport { defineConfig } from 'vite'\nimport { kxed } from './kxed-vite'\n\nexport default defineConfig({\n  plugins: [kxed()],\n})\n\n// 3. 生产同源托管（config/static_files.toml，支持单 SPA / 多 SPA 与 clean_urls 伪静态）：\n// [[spas]]\n// mount = \"/app\"\n// dir = \"dist\"\n// clean_urls = true";

const GAME_FRAMEWORK: &str = "import { createMasterClock, createGameConnection } from '@stringke/game-framework-core'\nimport { PixiStageManager } from '@stringke/game-framework-pixi'\nimport { GameShell, PixiStage, CountdownBar } from '@stringke/game-framework-web'\nimport '@stringke/game-framework-web/styles.css'\n\n// 60/90/120fps 单时钟驱动 PixiJS 8 + Spine 4.2 + GSAP，外链 CSS 兼容严格 CSP\nexport function GameApp(props: { adapter: any; connection: any; platform: any }) {\n  return (\n    <GameShell connection={props.connection} platform={props.platform}>\n      <PixiStage mode=\"embedded\" adapter={props.adapter} ariaLabel=\"主舞台\" />\n      <CountdownBar targetTimeMs={Date.now() + 15000} connection={props.connection} label=\"剩余时间\" />\n    </GameShell>\n  )\n}";

pub(super) const CLUSTER: &str = "# config/fabric.toml（全体实例共用同一份静态配置，通过环境变量 KXED__FABRIC__PSK 注入 >= 32 字节共享密钥）\nadvertise_cidr = \"private\"\n\n[cluster]\nbind = \"0.0.0.0:7900\"\n\n# 按环境选择组网方式：本机或局域网用 \"multicast\"，云 VPC 用 \"storage\"，K8s 固定种子用 \"seeds\"\n[discovery]\nmode = \"storage\"\n\n[placement]\nexpected_nodes = 3";

pub(super) enum Visual {
    Code(&'static str, &'static str),
    CodeDemo(&'static str, &'static str, &'static str),
    Screen,
    Cluster,
}

pub(super) enum LinkTarget {
    Doc(&'static str),
    Route(&'static str),
}

pub(super) struct FeatureLink {
    pub label: &'static str,
    pub target: LinkTarget,
}

pub(super) struct Feature {
    pub tab: &'static str,
    pub title: &'static str,
    pub text: &'static str,
    pub terms: &'static [(&'static str, &'static str)],
    pub links: &'static [FeatureLink],
    pub visual: Visual,
}

pub(super) const FEATURES: [Feature; 7] = [
    Feature {
        tab: "Procedure 双模契约",
        title: "写一个业务函数，同时拥有标准 REST 与强类型 RPC",
        text: "#[query]、#[mutation]、#[subscription] 在核心流水线里统一完成身份解析、角色权限、Validate 参数校验、Found<E> 记录绑定与 Policy 对象级授权。同一函数同时服务 REST 路由、/_rpc、Livecell、Tauri IPC、gRPC 与 MCP。",
        terms: &[
            (
                "Procedure",
                "带类型的服务端业务函数，八步安全流水线保证函数体未获授权绝不执行。",
            ),
            (
                "Found<E>",
                "按主键自动加载数据库记录并叠加租户与软删除过滤，强制配合 can 策略授权。",
            ),
        ],
        links: &[FeatureLink {
            label: "阅读 Procedure 教程",
            target: LinkTarget::Doc("docs/guide/02-procedures.md"),
        }],
        visual: Visual::Code("rust", PROCEDURE),
    },
    Feature {
        tab: "持久后台任务",
        title: "持久队列、定时调度与可靠事件内建在同一个 binary",
        text: "#[task] 编译期自动登记，调用 ctx.submit 即可异步入队或随业务数据库事务原子同提交。重试退避、死信保留、互斥锁与队列并发直接声明在宏属性上，切换 SQLite、PostgreSQL、MySQL 或 Redis 无需改动业务代码。",
        terms: &[
            (
                ".within(&txn)",
                "让后台任务或 durable 事件与业务 SQL 写入在同一个数据库事务里提交，不丢消息。",
            ),
            (
                "死信",
                "重试耗尽仍未成功的任务记录，支持用命令行或管理后台查看并重放。",
            ),
        ],
        links: &[FeatureLink {
            label: "阅读后台任务教程",
            target: LinkTarget::Doc("docs/guide/10-tasks.md"),
        }],
        visual: Visual::CodeDemo("rust", TASK, "task/doc-stats"),
    },
    Feature {
        tab: "有状态 Resident",
        title: "按业务 ID 全集群单实例串行，告别复杂的分布式锁",
        text: "房间、牌桌、实时文档或设备会话声明为 #[resident] 后，集群内任意节点收到 ctx.resident::<Room>(id).call(..) 都会透明路由到当前唯一 owner 实例串行执行，节点下线自动经接管门控安全迁移。",
        terms: &[
            (
                "Resident",
                "全集群同一时刻至多存在一个激活实例的有状态实体，方法调用天然互斥。",
            ),
            (
                "fence",
                "每次激活单调递增的纪元令牌，用于拦截前任节点延迟到达的过期存储写入。",
            ),
        ],
        links: &[FeatureLink {
            label: "阅读 Resident 教程",
            target: LinkTarget::Doc("docs/guide/14-residents.md"),
        }],
        visual: Visual::Code("rust", RESIDENT),
    },
    Feature {
        tab: "纯 Rust 管理后台",
        title: "无需前端打包链路，用服务端 Rust 搭出企业级后台",
        text: "Fly 在 SDUI 组件库之上提供完整的 Panel、Resource CRUD 表格与表单、全局搜索、CSV 导入导出、队列看板与带 TOTP 的多租户账户体系，浏览器只负责轻量 DOM 差量更新。",
        terms: &[
            (
                "SDUI",
                "Server-Driven UI：界面结构与交互状态留在服务端 Rust，天然复用后端权限模型。",
            ),
            (
                "Resource",
                "围绕业务实体声明列表筛选、新建编辑表单、行级动作与回收站的后台模块。",
            ),
        ],
        links: &[FeatureLink {
            label: "阅读 Fly 后台教程",
            target: LinkTarget::Doc("crates/livecell/docs/FLY-GUIDE.md"),
        }],
        visual: Visual::Screen,
    },
    Feature {
        tab: "前后端分离与 Vite",
        title: "零安全放宽同源代理、自动同步类型与多 SPA 同源托管",
        text: "通过 ./app vite plugin 导出与二进制版本绑定的单文件 Vite 插件，支持非根 base 子路径，开发期同源代理 /_rpc（含 WebSocket）并离线串联 rpc describe | rpc ts 自动同步 TypeScript 客户端；生产用 static_files.spa / spas 同源托管多 SPA 产物、clean_urls 伪静态与默认严格 CSP。",
        terms: &[
            (
                "vite plugin",
                "内嵌在应用二进制里的单文件 Vite 插件，支持 --check 漂移校验与 --rev 版本核对。",
            ),
            (
                "static_files.spas",
                "生产同源托管单或多 SPA 构建产物，支持按 Host/子路径路由、clean_urls 伪静态、不可变缓存与 blake3 ETag。",
            ),
        ],
        links: &[
            FeatureLink {
                label: "阅读 Vite 集成教程",
                target: LinkTarget::Doc("docs/guide/31-frontend-vite.md"),
            },
            FeatureLink {
                label: "Vite 插件参考",
                target: LinkTarget::Doc("crates/plugins/docs/VITE.md"),
            },
            FeatureLink {
                label: "查看 web-spa 示例",
                target: LinkTarget::Route("/examples/web-spa"),
            },
        ],
        visual: Visual::Code("ts", VITE),
    },
    Feature {
        tab: "前端游戏框架",
        title: "60/90/120fps 单时钟通用游戏底座（Web / 桌面 / 移动）",
        text: "@stringke/game-framework-{core,pixi,web} 基于 SolidJS、PixiJS 8、Spine 4.2 与 GSAP 构建，零具体玩法耦合，统一单时钟驱动渲染与动画，提供 bigint 高精度金额、三轨音控、6 层场景树与严格 CSP 外链样式，支持 Web、kxed-tauri 与移动端。",
        terms: &[
            (
                "MasterClock",
                "单一主时钟按秒数 dt 驱动 60/90/120fps 一致流速，并按 FPS 采样自适应降级画质档位。",
            ),
            (
                "<PixiStage />",
                "桥接 SolidJS 与 PixiJS 8 / Spine 4.2 舞台生命周期，卸载自动释放 GPU 上下文。",
            ),
        ],
        links: &[
            FeatureLink {
                label: "game-framework-core",
                target: LinkTarget::Doc("packages/game-framework-core/README.md"),
            },
            FeatureLink {
                label: "game-framework-pixi",
                target: LinkTarget::Doc("packages/game-framework-pixi/README.md"),
            },
            FeatureLink {
                label: "game-framework-web",
                target: LinkTarget::Doc("packages/game-framework-web/README.md"),
            },
        ],
        visual: Visual::Code("tsx", GAME_FRAMEWORK),
    },
    Feature {
        tab: "零改代码扩多实例",
        title: "从单实例扩到多实例集群，业务代码一行不改",
        text: "全部实例共用同一份 config/fabric.toml，按环境选择组网方式（multicast / storage / seeds），Fabric 加密网格即同步成员视图、分摊持久任务并按 HRW 一致性哈希重平衡 Resident 归属。",
        terms: &[
            (
                "Fabric",
                "框架内置的节点间成员发现与加密传输层，对业务代码完全透明。",
            ),
            (
                "HRW",
                "最高随机权重哈希：全体节点根据一致成员视图独立算出相同 owner，无单点主节点。",
            ),
        ],
        links: &[FeatureLink {
            label: "阅读多实例集群教程",
            target: LinkTarget::Doc("docs/guide/16-cluster.md"),
        }],
        visual: Visual::Cluster,
    },
];
