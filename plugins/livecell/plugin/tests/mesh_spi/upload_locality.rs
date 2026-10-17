//! UploadHandler 的存储作用域声明与进程拓扑：集群中声明进程本地存储时 start 失败，
//! 运行期才进入集群或没有声明共享存储时置位 `upload_store_degraded`。

use crate::scripted::{plugin, ScriptedMesh};
use kxed_core::testing::PluginHarness;
use kxed_core::ProcessTopology;
use kxed_plugin_livecell::{UploadHandler, UploadLocality, UploadedFile};

fn handler(locality: UploadLocality) -> UploadHandler {
    UploadHandler::new(|request| async move {
        Ok(UploadedFile {
            token: format!("stored/{}", request.name),
            name: request.name,
            content_type: request.content_type,
            size: request.bytes.len() as u64,
        })
    })
    .locality(locality)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_process_local_store_in_a_cluster_fails_the_start_closed() {
    let boot = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .state(ScriptedMesh::clustered().installed())
        .plugin(plugin().with_upload_handler(handler(UploadLocality::ProcessLocal)))
        .boot()
        .await;
    let error = match boot {
        Ok(mut running) => {
            running.shutdown().await.ok();
            panic!("a process-local upload store must not start in a cluster");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("UploadLocality::Shared"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn joining_a_cluster_marks_an_undeclared_store_degraded() {
    for (locality, degraded) in [
        (UploadLocality::Unspecified, true),
        (UploadLocality::ProcessLocal, true),
        (UploadLocality::Shared, false),
    ] {
        let topology = ProcessTopology::single_process();
        let livecell = plugin().with_upload_handler(handler(locality));
        let runtime = livecell.runtime();
        let mut running = PluginHarness::new()
            .topology(topology.clone())
            .plugin(livecell)
            .boot()
            .await
            .expect("a single process boots with any upload locality");
        assert!(
            !runtime.metrics_snapshot().upload_store_degraded,
            "{locality:?}"
        );
        topology.mark_clustered();
        assert_eq!(
            runtime.metrics_snapshot().upload_store_degraded,
            degraded,
            "{locality:?}"
        );
        running.shutdown().await.expect("shutdown livecell");
    }
}
