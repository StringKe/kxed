use kxed::prelude::*;

/// Fabric 内部类型与宏展开入口不进入 prelude。
fn main() {
    let _: Option<NodeId> = None;
    let _: Option<FabricHandle> = None;
    let _ = DISPATCH_KIND;
    let _ = dispatch_request;
}
