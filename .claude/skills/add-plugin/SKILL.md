---
name: add-plugin
description: 新增或修改官方 plugin 与 capability 时的配置、lifecycle、接线与发布检查
---
完整 lifecycle 细节见 `crates/core/docs/PLUGIN.md`，依赖方向与 crate 所有权见 `docs/maintainers/LAYOUT.md`（由 `cargo xtask manifest-check` 强制）。

## 配置与预检

- 新增配置用 `#[derive(Deserialize, ConfigSection)]` 加 `#[config(owners = [P])]` 声明独立 namespace、默认值与 `#[serde(deny_unknown_fields)]`；凭据类字段用 `SecretString`，可增长输入设明确上限。
- 只凭配置/构造参数即可判定的错误放 `Plugin::check_config` / `check_type_config`（由框架在 `config check` 与 `start` 前统一调用，不在 `build`/`start` 里重复调 `self.check_config`）；只能在 `start` 判定的配置错返回 `PluginError::config(..)`。
- 有进程内存储的 plugin 实现 `Plugin::process_local_surfaces` 并登记 `ProcessLocalSurface` 与 `docs/how-to/SCALING.md`（不自行调用 `ProcessTopology::check_process_local`）。

## Lifecycle 与边界

- `build` 只做同步校验与 state 提供；`start` 获取资源并立即登记到可被 `shutdown` 释放的位置（`start`/`ready` 失败会回滚全部已进入 `start` 的 plugin）；`ready` 做真实探测；`begin_drain` 停接新工作，`drain` 等在途工作，`shutdown` 释放资源。
- 需在有 Redis 时切后端的官方插件使用 `after::<RedisPlugin>()` 软边并在 `start` 读 `RedisPool`，不加硬依赖。
- 在 `start` 经 `http_transform`/`WsRoutes` 加路由的 plugin 实现离线 `routes(&ConfigRepository)`；组合 plugin 实现 `embedded_plugins()` 并在全部 hook 转发内嵌 plugin。
- typed state 归属当前 App（`Arc<T>`），禁用 global registry；不把无限阻塞操作放进 blocking 边界。

## Facade 接线、测试与文档

- 在 `crates/kxed/Cargo.toml` 加 feature 转发、在 `crates/kxed/src/plugins/` re-export，并同步 `crates/kxed/src/app/cli/builtin/about/mod.rs` 的 `FEATURES`（feature 只做依赖与导出，不绕过 lifecycle）。
- 覆盖项按 `.claude/rules/testing-contract.md`，harness 用 `kxed::testing::PluginHarness`；存储类插件同时遵循 `.claude/rules/plugin-storage.md`。
- 同步插件手册、[仓库布局](../../../docs/maintainers/LAYOUT.md)、[插件目录](../../../crates/plugins/docs/README.md)与[首页](../../../README.md)。新增主包特性时更新[能力表](../../../docs/reference/CAPABILITIES.md)，按[联动表](../../../docs/maintainers/WRITING.md#哪些改动要一起写)核对配置、示例和变更记录。
- 在示例里写明工作区或发布包来源。按最小特性清单检查代码，确认新插件的注册项、运行时开关和存储依赖齐全。配置样例把文件路径和段名放在一起，避免重复前缀。

## 完成条件

`cargo xtask package`、`cargo xtask manifest-check`、`cargo xtask docs-check` 与新增行为测试全部 `PASS`。
