# kxed-view

用 `view!` 将 Rust 组件组合成 HTML。模板由[过程宏](../view-macros/README.md)生成，更新和事件交给[视图运行时](../view-core/README.md)。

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

不要从客户端接收登记表，也不要按当前行顺序重新编号后派发旧事件。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
