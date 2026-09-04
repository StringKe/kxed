//! 扩展性 example：`Rating` 是 example crate 自己定义的字段类型，
//! 框架源码里不存在它，也没有为它注册任何东西。

mod page;
mod rating;
#[cfg(test)]
mod tests;

use kxed::plugins::livewire::LivewirePlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;

const HTTP_BIND: &str = "127.0.0.1:18081";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind(HTTP_BIND.parse()?)
        .plugin(LivewirePlugin::new().page("/", page::Feedback::default)?)
        .run()
        .await
}
