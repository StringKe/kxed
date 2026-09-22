mod page;

use kxed::axum::http::StatusCode;
use kxed::plugins::livecell::{Effect, LivecellPlugin, UploadHandler, UploadedFile};
use kxed::prelude::*;
use kxed::RuntimeConfig;
use page::ClusterPage;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let repository = ConfigLoader::new().load()?;
    let runtime_config = RuntimeConfig::from_repository(repository)?;

    // 必须显式提供：相对路径在多进程下各写各的 CWD，两台机器的上传会各自落盘、互相读不到，
    // 且会静默成功，不能给一个不安全的默认值。
    let shared_dir = std::env::var("KXED_EXAMPLE_SHARED_DIR")
        .map_err(|_| "set KXED_EXAMPLE_SHARED_DIR to a cluster-shared directory")?;

    let plugin = LivecellPlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let dir = shared_dir.clone();
            async move {
                // 生产环境应使用对象存储（S3/OSS）、共享卷（NFS/EFS）或集中存储；
                // 示例通过环境变量指定的本地共享目录支撑跨节点文件落盘与读取。
                std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
                let filename = format!("{}-{}", request.page, request.name);
                let target_path = std::path::Path::new(&dir).join(&filename);
                std::fs::write(&target_path, &request.bytes).map_err(|err| err.to_string())?;
                let size = request.bytes.len() as u64;
                Ok(UploadedFile {
                    token: format!("shared:{filename}"),
                    name: request.name,
                    content_type: request.content_type,
                    size,
                })
            }
        }))
        .page("/", ClusterPage::default)?;
    let realtime = plugin.runtime();

    App::new()
        .runtime_config(runtime_config)
        .routes(|router| {
            router.route(
                "/cluster-broadcast",
                get(move || {
                    let realtime = realtime.clone();
                    async move {
                        // 只供 cluster smoke 使用：证明 push 从非 owner 进程也能真实
                        // 扇出到另一个进程持有该 topic 订阅的连接。
                        let effect = Effect::Event {
                            name: "cluster:broadcast".to_string(),
                            payload: serde_json::json!({"marker": "cluster-fanout-smoke"}),
                        };
                        // push 失败必须变成非 200，否则门禁只会在对端 socket 上读超时，
                        // 拿不到真正的失败原因。
                        match realtime.push("cluster:broadcast", effect).await {
                            Ok(local) => {
                                (StatusCode::OK, format!("pushed to {local} local pages\n"))
                            }
                            Err(error) => (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                format!("push failed: {error}\n"),
                            ),
                        }
                    }
                }),
            );
        })
        .plugin(plugin)
        .run()
        .await
}
