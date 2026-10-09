use kxed::prelude::*;

/// Fabric 内部类型、宏展开入口和不常用的能力类型不进入 prelude，后者在各自的主题模块里。
fn main() {
    let _: Option<NodeId> = None;
    let _: Option<FabricHandle> = None;
    let _ = DISPATCH_KIND;
    let _ = dispatch_request;
    let _: Option<Reject> = None;
    let _: Option<MapCtx<()>> = None;
    let _: Option<TaskOptions> = None;
    let _: Option<TaskOutcome<()>> = None;
    let _: Option<RuntimeConfig> = None;
}
