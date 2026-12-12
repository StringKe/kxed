# kxed-view

`kxed` 统一前端视图门面 crate，聚合 `kxed-view-core` 运行时与 `kxed-view-macros` 的 `view!` 过程宏。

## 行事件与跨进程交接

事件 ID 只在生成它的页面和模板版本内有效。普通 `dispatch_event_checked` 对重复键或已发现的路径碰撞返回 `Ambiguous`，对已删除的行返回 `NotFound`。两种情况都不会执行回调。单层无符号整数行在键小于 2²¹、槽号和局部处理器编号均小于 16 时直接编码，其他嵌套路径使用进程内指纹。两个进程可能各自只见过碰撞路径中的一条，接管节点不能仅凭指纹确定原事件属于哪一行。

跨进程接管同一页面时，宿主按以下顺序保留绑定。

1. 每页创建一份 `EventRegistry`。首屏使用 `RenderSink::with_event_registry`，快照和补丁使用 `materialize_html_with_registry` 和 `diff_blocks_with_registry`，共用同一份登记表。
2. 用 `registry.snapshot_for_page(generation)` 把有序映射与对应页面状态一起保存在可信的服务端存储。代次由宿主分配，每次新挂载或模板变更都要更换。新增绑定后同步更新快照。
3. 接管节点先核对事件所属的页面代次和服务端当前代次。两者必须相同，因为不同页面可能复用相同的顺序号。缺少代次或代次不符时拒绝旧事件。
4. 用 `EventRegistry::restore_for_page(&bytes, generation)` 恢复原表。成功后用 `view.dispatch_registered_event(id, &event, &registry)`，它只接受原表登记的编号。缺少快照、恢复失败或版本切换时，拒绝旧事件并重新挂载页面。

不要从客户端接收登记表，也不要按当前行顺序重新编号后派发旧事件。

本 crate 隶属 [kxed](https://crates.io/crates/kxed) 工作区，源码与完整文档见 [StringKe/kxed](https://github.com/StringKe/kxed)。
