# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。
这些 macro 使用 Cargo.toml 中 facade 的实际依赖名，依赖被 rename 后仍展开到同一公开 API。
应用应使用 facade re-export 的 macro，不应直接依赖本包。

API 文档：https://docs.rs/kxed-macros
