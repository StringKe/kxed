# kxed-view-core

[视图组件](../view/README.md)使用此包生成 HTML、比较局部变化和分派事件。

| 类型 | 用途 |
| --- | --- |
| `HtmlBuffer`、`RenderSink` | 在共享缓冲区中渲染 HTML |
| `BlockSnapshot` | 比较渲染前后的块，找出需要更新的内容 |
| `EventScope`、`EventRegistry` | 按页面和事件编号定位回调 |
| `ComponentCache` | 按依赖版本复用组件结果 |

写业务模板可以直接从 [`kxed-view`](../view/README.md#组合组件) 使用这些类型。宿主需要自行持有快照、缓存或响应式状态时，再按照以下流程接入。

## 快照与补丁

1. 首屏用 `RenderSink::new` 共用 `HtmlBuffer` 与 `AssetCollector`，或调用 `render_with_assets()`。准备在浏览器里应用补丁时保留注释锚点。`render_to_clean_string()` 和启用 `http` 后的 `CompiledView::into_response` 用于只输出 HTML 的情况。
2. 调用 `View::snapshot()` 保留旧的 `BlockSnapshot`。状态变化后用相同模板取得新快照，调用 `diff_blocks(&old, &new, &mut scratch)`。`DiffScratch` 可以连续复用。需要从快照完整还原一段 HTML 时用 `materialize_html()`。
3. 检查 `PatchOp`。动态槽可以局部替换，带键列表通过 `KeyedPatchOp` 表示行变化。行键的 UTF-8 编码超过 256 字节时可能回退为整块替换。使用短而稳定的业务主键。见[长度边界测试](../view/tests/audit_82d93c301_regressions.rs)。
4. 使用页级 `EventRegistry` 时，渲染、还原 HTML 与比较快照都传入同一份登记表，分别用 `with_event_registry`、`materialize_html_with_registry` 和 `diff_blocks_with_registry`。跨进程恢复前必须先校验[页面代次](../view/README.md#行事件与跨进程交接)。

`JsonPatchFrame` 与 `BinaryPatchFrame` 表达补丁帧，`HydrateManifest` 和 `WireTemplateDef` 描述模板。传输、页面归属和断线重挂由宿主负责。应用补丁前核对页面和基准版本。旧快照已经丢失时，应从当前状态重新渲染。

## 缓存与失效

用 `ComponentCache::with_capacity` 限制缓存条数。调用 `get_or_render` 时提供 `CacheKey::new(component_id, tenant_id, auth_epoch)`、属性和 `DepStore`。同一租户中不同用户看到的结果不同时，属性或缓存作用域也要区分用户。缓存命中不能代替授权。

- 在渲染闭包中用 `DepTracker::track(dep_id)` 登记每个影响输出的依赖。数据变化时调用 `DepStore::bump(dep_id)`。全量重载用 `reset_all`，租户失效用 `invalidate_tenant`。
- 命中还要求属性相等、依赖存储和重置代次一致。写入或重置期间会逐项核对依赖版本。多个依赖可能在不同时刻读取，需要原子视图时由上游提供一致的数据快照。
- 用 `hits()`、`misses()` 和 `len()` 观察缓存。排查串租户、权限变化或过期结果时，先检查键、属性和依赖登记，再检查[并发回归用例](tests/cache_concurrency.rs)。

## 响应式状态

每页创建 `ScopedRuntime::new()` 或 `with_limits(ReactiveLimits)`，在 `with_runtime(&mut runtime, || ...)` 内建立 `signal`、`memo` 与 `effect`。用 `batch` 合并一组写入。需要显式处理创建错误时使用 `try_signal`、`try_memo`、`try_effect`。

动态子树用 `create_child_owner` 创建子作用域，在 `with_owner` 中注册依赖和 `on_cleanup`。卸载时调用 `dispose_owner`。验证卸载后再次改值，不应触发原子树的订阅。接口与边界见[响应式测试](tests/keyed_and_reactive_suite.rs)。

```bash
cargo test --locked -p kxed-view-core --test core_suite --test keyed_and_reactive_suite --test cache_concurrency
```

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
