# kxed-view-core

`kxed-view` 的零 `unsafe` 核心运行时，提供共享缓冲区 SSR（`HtmlBuffer` / `RenderSink`）、`BlockSnapshot` 增量差分、`EventScope` / `EventRegistry` 精确事件派发、基于依赖版本号的 `ComponentCache` 与细粒度响应式原语。

本 crate 隶属 [kxed](https://crates.io/crates/kxed) 工作区，源码与完整文档见 [StringKe/kxed](https://github.com/StringKe/kxed)。
