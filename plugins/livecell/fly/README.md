# kxed-livecell-fly

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate，提供 `ResourceContract` 和列表、新建、编辑、详情四种 CRUD 页面。它拥有 service 调用、保存与删除流程、路由和页面状态重建。字段、布局、表格、表单状态、页面外壳和 CSS 由 SDUI 提供。

直接依赖 `kxed-livecell-fly`，或在 `kxed` 上启用 `livecell-fly`，从 `kxed::plugins::livecell::fly` 导入。SDUI 基础组件通过 `kxed_livecell_fly::sdui` 或原来的独立 crate 使用。Fly 不依赖 facade、Fabric 或 host runtime。

`ResourceContract` 显式声明表单、表格、详情、校验、提交转换和记录投影。实现方提供 `records`、`find`、`create`、`update`、`delete`，可以使用自己的 service。所有异步操作发生在 `mount` 或 event handler，`render` 保持同步。`record_value` 只应包含允许展示和编辑的字段。

`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 通过 `ResourceRoutes` 交换 URL 和记录 ID。编辑与详情每次 mount 重新取数；`mount_form` 的一次性副作用只在 `MountReason::Initial` 下执行。重挂会恢复表单输入并重新取得记录。

权限与租户条件由 service 检查。隐藏按钮只改变显示，不能替代服务端授权。查询与每次写入都需要包含租户条件。可运行 consumer 见 `examples/livecell-foundation`。

```bash
cargo test --locked -p kxed-livecell-fly -p kxed-livecell-sdui
cargo check --locked -p kxed-example-livecell-foundation
```
