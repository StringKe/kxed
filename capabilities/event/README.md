# kxed-event

`kxed-event` 提供 typed、bounded、best-effort 的 server-side Event capability。它可以直接依赖并注册到 `PluginManager`，`kxed` facade 也会在默认 assembly 中安装同一个 `EventPlugin`。

应用通过 `Events` 声明 Event，通过 `EventPlugin` 组装能力，通过 `EventService` 显式发布或接收 Fabric 的 `KIND_EVENT`。connection push 与 topic broadcast 由上层 assembly 在 Presence 的 uid route 之上实现，不由该 crate 接管。
