# kxed-view-core

[视图组件](../view/README.md)使用此包生成 HTML、比较局部变化和分派事件。

| 类型 | 用途 |
| --- | --- |
| `HtmlBuffer`、`RenderSink` | 在共享缓冲区中渲染 HTML |
| `BlockSnapshot` | 比较渲染前后的块，找出需要更新的内容 |
| `EventScope`、`EventRegistry` | 按页面和事件编号定位回调 |
| `ComponentCache` | 按依赖版本复用组件结果 |

有写入或重置进行时，缓存会逐项检查版本。多个依赖可能在不同时刻读取，不能把一次渲染当成事务快照。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
