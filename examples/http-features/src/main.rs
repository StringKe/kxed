//! HTTP 层的可选能力：Server-Sent Events 推送、multipart 上传、静态文件挂载、进程内 TLS 与 HTTP/2。
//! 静态文件、TLS 与 HTTP/2 不需要路由代码，编入 feature 后由配置打开，见 README。

mod feed;
#[cfg(test)]
mod tests;
mod uploads;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> Result<(), String> {
    App::exit_on_config_error(app(ConfigLoader::new()))?
        .run()
        .await
        .map_err(text)
}

pub(crate) fn app(loader: ConfigLoader) -> Result<App, String> {
    let repository = loader.load().map_err(text)?;
    let runtime = RuntimeConfig::from_repository(repository).map_err(text)?;
    Ok(App::new().runtime_config(runtime).routes(|router| {
        router
            .route("/", get(index))
            .route("/rooms/{room}/events", get(feed::events))
            .route("/rooms/{room}/announce", post(feed::announce))
            .route("/uploads", post(uploads::receive));
    }))
}

async fn index() -> &'static str {
    "http-features\n"
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
