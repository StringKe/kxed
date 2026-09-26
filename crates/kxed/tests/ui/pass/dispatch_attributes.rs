#![deny(warnings)]

use kxed::prelude::*;

/// 公开入口保留文档与弃用标记，生成代码自身不触发弃用告警。
#[dispatch]
#[deprecated(note = "use current_call")]
pub async fn legacy_call(value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

fn main() {
    #[allow(deprecated)]
    let _ = legacy_call(1);
}
