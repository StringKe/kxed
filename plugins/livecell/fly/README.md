# kxed-livecell-fly

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate，提供 `ResourceContract` 和列表、新建、编辑、详情四种 CRUD 页面。它拥有 service 调用、保存与删除流程、路由和页面状态重建。字段、布局、表格、表单状态、页面外壳和 CSS 由 SDUI 提供。

直接依赖 `kxed-livecell-fly`，或在 `kxed` 上启用 `livecell-fly`，从 `kxed::plugins::livecell::fly` 导入。SDUI 基础组件通过 `kxed_livecell_fly::sdui` 或原来的独立 crate 使用。Fly 不依赖 facade、Fabric 或 host runtime。

`ResourceContract` 显式声明表单、表格、详情、校验、提交转换和记录投影。实现方提供 `access`、`records`、`find`、`create`、`update`、`delete`，可以使用自己的 service。所有异步操作发生在 `mount` 或 event handler，`render` 保持同步。`record_value` 只应包含允许展示和编辑的字段。

`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 通过 `ResourceRoutes` 交换 URL 和记录 ID。编辑与详情每次 mount 重新取数；`mount_form` 的一次性副作用只在 `MountReason::Initial` 下执行。重挂会恢复表单输入并重新取得记录。

`access(viewer, id)` 返回 `ResourceAccess`，默认没有权限。`id == None` 检查列表和新建权限，`Some(id)` 检查对应记录的查看、修改和删除权限。页面每次 mount、event 和列表取数都重新检查，行链接和内置动作使用同一份权限结果。`without_delete`、`without_row_delete` 和详情页默认关闭的删除操作同时拒绝直接事件调用。拒绝页面权限后清空当前记录或表单，重新进入页面才能恢复使用。

所有数据操作和 `mount_form` 接收 runtime 提供的可信 `Viewer`。service 必须将 tenant 与行级条件应用于查询、总数及每次写入，不能使用表单或事件 metadata 里的身份。写入时的条件不能由先前的权限检查替代。自定义动作也必须自行授权。可运行 consumer 见 `examples/livecell-foundation`；其中便签是公开示例，显式使用 `ResourceAccess::all()`。

```bash
cargo test --locked -p kxed-livecell-fly -p kxed-livecell-sdui
cargo check --locked -p kxed-example-livecell-foundation
```
