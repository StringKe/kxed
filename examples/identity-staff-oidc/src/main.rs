//! 员工统一身份示例入口：Fly 后台 + Passkey + OIDC 服务端 + 受限 MCP。

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_identity_staff_oidc::app(ConfigLoader::new())?
        .run()
        .await
}
