# kxed-fabric

`kxed-fabric` 是可独立依赖的有界本机与多进程 transport runtime，提供 membership、session、codec、credit、ask/ack、routing、backpressure 与 shutdown substrate。N=1 与 N>1 使用同一实现。

```toml
[dependencies]
kxed-fabric = "0.1"
```

应用可以直接组合这个 package，也可以使用 `kxed` facade 提供的官方默认组合。业务代码不需要暴露进程身份或成员选举。

配置 `fabric.psk` 后，TCP 握手增加一轮连接绑定的双向 MAC 质询，gossip 的每个被解析 kv 带 keyed MAC。它只提供端点准入：握手后的数据帧没有加密也没有完整性保护，端口仍必须限制在可信私网。密钥是全集群共享的静态值，没有「同时接受新旧密钥」的过渡态，轮换见仓库 `SECURITY.md`。

调用 `FabricHandle::shutdown_by` 执行带 deadline 的有序退出，并返回是否在预算内完成。最后一个公开 `FabricHandle` 被释放而未显式退出时，runtime 会执行 emergency stop，取消并释放内部 owned task；内部 task 使用 detached handle，不会反向延长公开 owner 的生命周期。

API 文档：https://docs.rs/kxed-fabric
