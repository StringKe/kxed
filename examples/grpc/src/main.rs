//! 由 `proto/greeter.proto` 生成的 tonic service 与业务 HTTP 路由共用公网端口，service 方法从请求扩展取 `AppCtx`，
//! 错误经 `kxed::grpc::status` 转成 gRPC 状态。

mod archive;
mod greeter;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

pub(crate) mod proto {
    tonic::include_proto!("kxed.example.greeter");
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::exit_on_config_error(app(ConfigLoader::new()))?
        .run()
        .await
}

/// 明文 gRPC 客户端直接发 HTTP/2 前言，所以默认打开 h2 与 h2c；配置文件与环境变量仍可覆盖这两项。
pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let loader = loader
        .with_default("server.http.h2.enabled", true)?
        .with_default("server.http.h2.h2c", true)?;
    let runtime = RuntimeConfig::from_repository(loader.load()?)?;
    Ok(App::new()
        .runtime_config(runtime)
        .provide(greeter::Greeted::default())
        .provide(archive::Archived::default())
        .routes(|router| {
            router.route("/", get(|| async { "grpc example\n" }));
        })
        .axum_router(greeter::router()))
}
