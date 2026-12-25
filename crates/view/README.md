# kxed-view

用 `view!` 将 Rust 组件组合成 HTML。模板由[过程宏](../view-macros/README.md)生成，更新和事件交给[视图运行时](../view-core/README.md)。

在主包启用 `view`，从 `kxed::view::prelude::*` 导入模板和渲染接口。独立使用 `kxed-view` 时从 `kxed_view::prelude::*` 导入。按输出目的选择接口。

| 需求 | 入口 |
| --- | --- |
| 在另一个模板里插入组件 | 返回 `impl View`，父模板用 `{child()}` 嵌入 |
| 把若干片段按顺序输出 | 返回 `impl RenderSsr`，用元组、`Option` 或已有视图组合 |
| 返回静态 HTML | `render_to_clean_string()` 去掉用于更新的注释锚点。事件属性仍可能存在。单独使用 `kxed-view` 时开启 `http` 后，`view!` 生成的 `CompiledView` 也可直接作为 `IntoResponse` 返回 |
| 收集组件的脚本和样式 | `render_with_assets()` 同时返回 HTML 和 `Assets`。需要在子树里收集内容时用 `RenderSink::capture`，保留事件作用域与资源 |
| 给在线页面做增量更新 | 保留 `View`，记录 `snapshot()`，使用[快照与补丁](../view-core/README.md#快照与补丁)。在线页面的状态和重连由 [Livecell](../livecell/docs/LIVECELL.md) 处理 |

## 组合组件

普通组件返回 `impl View`。父视图直接嵌入子视图，最外层再生成 HTML。

```rust
use kxed_view::prelude::*;

fn badge(label: &str) -> impl View + '_ {
    view! { <span class="badge">{label}</span> }
}

let page = view! { <main>{badge("已保存")}</main> };
assert_eq!(page.render_to_clean_string(), r#"<main><span class="badge">已保存</span></main>"#);
```

需要快照、差异计算或事件派发的模板保留 `impl View`。只需按顺序输出多段内容时，可以返回 `impl RenderSsr`，用元组组合视图、文本和 `Option`。各项共用同一个输出缓冲区和资源收集器。实现动态插件或自定义输出时才需要直接操作 `RenderSink`。

### 在列表中保留记录身份

`@for label in labels { ... }` 使用位置作为键，适合顺序不会变化的静态列表。会排序、筛选、插入或删除的记录使用 `@for row in &rows key=row.id { ... }`。同一层列表的行键应稳定且唯一。避免把页内序号当成记录 ID。

模板支持 `@let`、`@if`、`@match`、条件属性和事件。写法与编译错误见[宏参考](../view-macros/README.md)。[完整示例](tests/view_macro_e2e.rs)展示了从状态生成视图、更新分支和重排行的过程。

## 行事件与跨进程交接

事件 ID 只对生成它的页面和模板版本有效。`dispatch_event_checked` 遇到以下情况时不会执行回调。

| 返回值 | 原因 |
| --- | --- |
| `Ambiguous` | 行键重复，或当前进程已发现路径碰撞 |
| `NotFound` | 目标行已删除 |

单层无符号整数行的键小于 2²¹、槽号和局部处理器编号都小于 16 时，事件 ID 直接编码。其他路径使用进程内指纹。两个进程可能各自只见过碰撞路径中的一条，接管时不能只看指纹。

跨进程接管同一页面时，宿主按以下顺序保留绑定。

1. 每页创建一份 `EventRegistry`。首屏使用 `RenderSink::with_event_registry`，快照和补丁使用 `materialize_html_with_registry` 和 `diff_blocks_with_registry`，共用同一份登记表。
2. 用 `registry.snapshot_for_page(generation)` 把有序映射与对应页面状态一起保存在可信的服务端存储。代次由宿主分配，每次新挂载或模板变更都要更换。新增绑定后同步更新快照。
3. 接管节点先核对事件所属的页面代次和服务端当前代次。两者必须相同，因为不同页面可能复用相同的顺序号。缺少代次或代次不符时拒绝旧事件。
4. 用 `EventRegistry::restore_for_page(&bytes, generation)` 恢复原表。成功后用 `view.dispatch_registered_event(id, &event, &registry)`，它只接受原表登记的编号。缺少快照、恢复失败或版本切换时，拒绝旧事件并重新挂载页面。

事件登记表保留在服务端。重排后仍按原表分派，不能用当前行顺序重新编号来解释旧事件。`EventRegistry`、`DispatchOutcome` 与 `Event` 从 `kxed_view` 根导入。

验证时先记录一行按钮的事件 ID，改变排序，再触发旧 ID。回调应只命中原来的记录。删除该记录后应返回 `NotFound`。跨进程重新挂载后，旧代次应被拒绝。见[行事件测试](tests/event_dispatch_suite.rs)和[接管测试](tests/event_process.rs)。

```bash
cargo test --locked -p kxed-view --test dx_polish_regressions --test event_process
cargo test --locked -p kxed-view-core --features http --lib compiled_view_into_response_returns_clean_utf8_html
```

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
