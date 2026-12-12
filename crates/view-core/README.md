# kxed-view-core

`kxed-view` 的零 `unsafe` 核心运行时，提供共享缓冲区 SSR（`HtmlBuffer` / `RenderSink`）、`BlockSnapshot` 增量差分、`EventScope` / `EventRegistry` 精确事件派发、基于依赖版本号的 `ComponentCache` 与细粒度响应式原语。

`ComponentCache` 在依赖写入或重置期间逐项核对已记录的版本，防止多个写入同时进行时复用旧值。没有在途写入且版本一致时，命中缓存无需扫描依赖。一次渲染读取的多个依赖仍可能来自不同时间点。

本 crate 隶属 [kxed](https://crates.io/crates/kxed) 工作区，源码与完整文档见 [StringKe/kxed](https://github.com/StringKe/kxed)。
