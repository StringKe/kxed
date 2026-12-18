# kxed-view-macros

`view!` 在编译时解析模板，生成静态 HTML 块和增量更新所需的快照代码。模板解析使用 `rstml`。

写组件时从 [kxed-view](../view/README.md#组合组件) 引入宏。使用 `kxed` 主包时启用 `view`，从 `kxed::view::prelude::*` 导入。运行时渲染和事件分派见 [kxed-view-core](../view-core/README.md)。

## 模板写法

| 目标 | 写法 | 约定 |
| --- | --- | --- |
| 文本与子组件 | `<span>{label}</span>`、`{badge("已保存")}` | 常量文本用字符串字面量，表达式放在花括号里。普通文本会转义，`PreEscaped` 仅接收已确认安全的 HTML |
| 临时绑定 | `@let (name, count): (&str, usize) = pair;` | 支持模式、类型和同名遮蔽。作用域限于所在模板块，同一轮渲染中初始化一次 |
| 切换分支 | `@if ok { <p>"完成"</p> } else { <p>"等待"</p> }` | `@match` 使用 Rust 模式，各分支用花括号包含模板 |
| 静态顺序列表 | `@for label in labels { <li>{label}</li> }` | 省略键时，以从零开始的当前位置标识行 |
| 会变更顺序的列表 | `@for row in &rows key=row.id { <li>{&row.name}</li> }` | 用唯一、稳定的记录键。排序后原行事件仍应指向同一条记录 |
| 属性 | `<meta name="theme-color" media={media} content="#ffffff" />`、`<link rel="preload" as="font" href="/inter.woff2" />` | 支持 HTML 属性 `media` 和 `as`，包括动态值。属性组可用 `..attrs` 展开 `AttrBag` |
| 点击回调 | `on:click=move \|\| count.update(\|n\| *n += 1)` | 宏生成事件标识，宿主负责接收事件并[定位处理器](../view/README.md#行事件与跨进程交接) |

## 定位编译与交互问题

- 标签不接受某个属性时，先核对元素类型。比如 `href` 应写在链接上，[错误属性用例](../view/tests/ui/invalid_attr_on_div.rs)展示编译器如何拒绝无效组合。
- 对静态链接，[不安全的 URL 用例](../view/tests/ui/unsafe_javascript_url.rs)展示了被拒绝的输入。动态链接来自外部时，先按业务允许的路径、协议与目标校验，再交给模板。
- 使用同一份记录重排后，核对首屏 HTML、快照与事件。若仅在重排后命中错误行，检查是否省略了 `key`，或多行共用了同一个键。
- 可在[模板综合用例](../view/tests/view_macro_e2e.rs)查看多分支模板和列表差异，在[属性和作用域用例](../view/tests/dx_polish_regressions.rs)查看 `@let`、无键循环和同级组件事件隔离。

```bash
cargo test --locked -p kxed-view --test view_macro_e2e --test dx_polish_regressions
```

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
