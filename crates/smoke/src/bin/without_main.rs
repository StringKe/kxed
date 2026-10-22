//! 不经 `#[kxed::main]` 的入口：自建 runtime 直接调 `App::run`，验证带本 App 的命令词启动时被拒绝而不是启动服务。

use kxed::app::Exit;
use kxed::prelude::*;
use std::process::ExitCode;

#[kxed::tokio::main]
async fn main() -> ExitCode {
    match App::new().run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => match error.downcast_ref::<Exit>() {
            Some(exit) => ExitCode::from(exit.code),
            None => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        },
    }
}
