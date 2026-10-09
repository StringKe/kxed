//! 扩展性 example：`Rating` 是 example crate 自己定义的字段类型，
//! 框架源码里不存在它，也没有为它注册任何东西。

mod page;
mod rating;
#[cfg(test)]
mod tests;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用不调用 `config`，按工作目录读取。
        .config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
        .plugin(LivecellPlugin::new().page("/", page::Feedback::default)?)
        .run()
        .await
}
