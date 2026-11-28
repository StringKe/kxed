---
name: add-plugin
description: 新增或修改官方 plugin 与 capability crate 时的依赖、配置、lifecycle、测试与发布检查
---
## 依赖与位置

官方集成 Plugin 放在 `plugins/<name>/`，package 名 `kxed-plugin-<name>`。只依赖 `kxed-core`、对应成熟生态库和其他官方 plugin 的前向依赖，不依赖 facade `kxed`，不依赖也不访问 Fabric。

Livecell 的 `engine`、`sdui`、`fly` 和 `plugin` 位于 `plugins/livecell/`。前三者是独立 library，package 名分别为 `kxed-livecell`、`kxed-livecell-sdui`、`kxed-livecell-fly`，按 runtime <- 基础组件 <- 应用层依赖，不依赖 `kxed-core`、facade 或 Fabric，也不实现 Plugin。`kxed-plugin-livecell` 是依赖 core 的 host adapter，遵循 Plugin lifecycle。

capability crate 放在 `capabilities/<name>/`，package 名 `kxed-<name>`，由 facade 作为非可选依赖接入默认 assembly。Task 依赖 `kxed-core` 与 `kxed-macros`，禁止依赖 Fabric；分发接线经 core SPI 由 facade 私有 assembly 注入。Event、Presence 与 Resident 可以依赖 core 和 Fabric，Event 与 Resident 还依赖 macros。`NodeId`、`Dest`、`FabricHandle` 和 owner 选择不进入公开 API。

## 配置

新增配置进入 typed `ConfigSection`：独立 namespace、默认值、启动期校验，用 `#[derive(Deserialize, ConfigSection)]` 声明并写 `#[config(owners = [P])]` 登记 owner，预检与 start 才按同一注册清单认领它。有进程内实现的存储类 plugin 实现 `Plugin::process_local_surfaces`，框架拿它的结果问 `ProcessTopology::check_process_local`，plugin 自己不调用；名字加进 `fabric.allow_process_local` 合法名单并补对应的 degraded gauge 与告警。只凭配置与构造参数就能判定的错误（例如互斥选项、缺少的依赖配置）放进 `Plugin::check_config`，对任何实例都成立的部分放进 `Plugin::check_type_config`，`check_config` 默认委托它、覆写时在开头先调用它。这两类判定由框架调用，plugin 的 `build` 与 `start` 里不写 `self.check_config(..)`：启动时在每个 plugin 的 `build` 之前各跑一次，`config check` 预检对注册实例跑同一组、对 `App::declare_plugin` 只声明的类型调用 `check_type_config`，预检与启动因此给出同一结论。不要把这类判定只写在 `build` 或 `start` 里。`build` 阶段的失败整体算配置类；只能在 `start` 里下结论的配置判定写 `PluginError::config(..)`，或对已有结果写 `.map_err(PluginError::into_config)?`，这样 `serve` 与启动档命令的退出码同预检一致（见 `docs/CONFIGURATION.md` 的「配置预检」）。密码、token、URL 和 cookie key 使用 `SecretString` 等 `secrecy` 类型。为可增长输入设置明确上限，并在 README 写出 typed key 与组合上限。非法、非 UTF-8 或未知 typed field 必须启动期 fail closed。

## Lifecycle

```text
declare -> build -> start -> ready -> admission
                                    |
shutdown <- reverse shutdown <- reverse drain <- reverse begin_drain
```

`Plugin` 有 7 个 lifecycle hook、3 种上下文，另有 `process_local_surfaces`、`check_config`、`check_type_config` 三个只读配置、不连外部服务的判定方法（见上一节），离线 `routes(&ConfigRepository)` 与类型级 `embedded_plugins()` 两个声明：在 `start` 里经 `http_transform` 或 `WsRoutes` 加路由的 plugin 实现 `routes`，让离线的 `./app routes` 列出它们；内部承担其他 plugin 职责的组合 plugin 实现 `embedded_plugins` 列出它们，并在自己的全部 hook（含三个判定方法）里转发内嵌 plugin。注册期 `declare(&self, &mut PluginDeclaration)` 声明 `require`、`after`、`require_capability`、`provide_capability` 与 `completion_barrier`；`build` 拿 `&mut PluginBuild`；`start` 与 `ready` 共用 `PluginRun`，`provide` 只在 `start`、`seal_http_pipeline` 只在 `ready` 可用，阶段不对返回 `PluginError::WrongPhase`；`begin_drain`、`drain` 与 `shutdown` 共用 `PluginStop`，超时的停止阶段先取消 `stop_token()`、宽限后丢弃，`shutdown` 经 `ctx.abandoned()` 得知并补做收尾。官方插件要在有 Redis 时换后端就用 `after::<RedisPlugin>()` 软边加 `start` 里读 `RedisPool`，不把 Redis 写成硬依赖。

`build` 只做同步校验和 state 提供，`start` 获取资源并注册 managed task，`ready` 完成真实探测。退出是共享一个 deadline 的逆拓扑遍历：`begin_drain` 整轮只停止接纳新工作、给客户端发最后一帧，跑完才进入 `drain` 轮等待在途工作，最后 `shutdown` 释放资源。`start` 或 `ready` 失败走同一套退出遍历回滚全部进入过 `start` 的 plugin，含失败者自己，所以 `start` 一拿到资源就要登记到能被 `shutdown` 释放的位置。细节以 `crates/core/docs/PLUGIN.md` 第 4 节为准。typed state 属于当前 App 并以 `Arc<T>` 共享，不使用 global registry。HTTP 阶段固定为 `Security -> Session -> Authentication -> Authorization -> ApplicationHooks`，注册冲突在启动期失败。plugin 不得把无限阻塞操作放入 blocking 边界。

## 测试

Plugin 与配置的测试覆盖项以 `testing-contract` rule 为准。使用 `kxed::testing::PluginHarness` 或 `kxed-core` testing feature 的同一 harness。独立 library 通过公开 API、协议和真实 consumer 验证，不引入 Plugin lifecycle。

## Facade 接线

官方集成在 `crates/kxed/Cargo.toml` 加 optional dependency 与 feature，在 `kxed::plugins` re-export。capability 使用非可选依赖，由默认 assembly 注册。feature 只选择依赖和 re-export，不绕过 lifecycle，不隐式创建外部连接。

## 文档与发布

更新 plugin README、`docs/LAYOUT.md` 的官方 integration 表、`crates/plugins/docs/README.md` 与 `README.md` 的官方插件说明。README 的依赖写 crates.io `0.0.x-alpha` 版本号（如 `kxed = { version = "0.0.1-alpha", features = [...] }`）。每个公开 crate 必须有独立 package metadata 与 README，依赖在根 `[workspace.dependencies]` 登记时写 `workspace = true`（`cargo xtask manifest-check`）。`cargo xtask package` 的 facade consumer 与 direct plugin consumer 都必须编译并运行通过。

## Done means

`cargo xtask package` `PASS`，新增覆盖点的测试 `PASS`，README 与 `docs/LAYOUT.md` 已同步。
