# kxed-fabric

`kxed-fabric` 是可独立依赖的有界本机与多进程 transport runtime，提供 membership、session、codec、credit、ask/ack、routing、backpressure 与 shutdown substrate。N=1 与 N>1 使用同一实现。

```toml
[dependencies]
kxed-fabric = "0.1"
```

应用可以直接组合这个 package，也可以使用 `kxed` facade 提供的官方默认组合。业务代码不需要暴露进程身份或成员选举。

调用 `FabricHandle::shutdown_by` 执行带 deadline 的有序退出，并返回是否在预算内完成。最后一个公开 `FabricHandle` 被释放而未显式退出时，runtime 会执行 emergency stop，取消并释放内部 owned task；内部 task 使用 detached handle，不会反向延长公开 owner 的生命周期。

API 文档：https://docs.rs/kxed-fabric
