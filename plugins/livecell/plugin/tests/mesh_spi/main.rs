//! 跨进程 SPI 的合同：host 注入的 `LivecellMesh` 是 plugin 判定集群形态、铸造归址
//! token 与 fail-closed 的唯一依据。整组用例不链接 facade 也不链接 Fabric，
//! 依赖方向因此由能否编译并跑通来证明，而不是由声明来证明。

mod activation;
mod document;
mod first_screen;
mod recovery;
mod scripted;
mod stopped_owner;
mod undelivered;
mod upload_admission;
mod upload_locality;
mod upload_release;
#[cfg(feature = "auth")]
mod viewer_check;

use kxed_core::testing::PluginHarness;
use kxed_core::ProcessTopology;
use kxed_livecell::LivecellRuntime;
use kxed_plugin_livecell::{LivecellForward, LivecellPlugin, MountError, Viewer};
use scripted::{plugin, FailAfterLivecell, Neighbour, ScriptedMesh, Timeline, PINNED_TAG};
use std::sync::{Arc, Mutex};

async fn mint_token(runtime: &LivecellRuntime) -> String {
    runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount the probe page")
        .page
}

fn timeline() -> Timeline {
    Arc::new(Mutex::new(Vec::new()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clustered_host_mesh_turns_the_forwarder_on() {
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(plugin())
        .boot()
        .await
        .expect("boot livecell against a scripted mesh");

    running
        .require_state::<LivecellForward>()
        .expect("forward auto resolves on once the host reports a cluster");
    let status = running
        .status::<LivecellPlugin>()
        .expect("livecell reports a readiness status");
    assert!(status.ready, "{status:?}");
    assert_eq!(status.failure_count, 0, "{status:?}");
    assert_eq!(running.ws_route_paths(), ["/_livecell"]);

    running.shutdown().await.expect("shutdown livecell");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disabled_forward_keeps_the_forwarder_out_of_state() {
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::single_process().installed())
        .config_override("livecell.forward.enabled", serde_json::json!(false))
        .plugin(plugin())
        .boot()
        .await
        .expect("boot livecell against a single process mesh");

    assert!(
        running.state::<LivecellForward>().is_none(),
        "显式关闭 forward 的进程不建转发器"
    );
    running
        .require_state::<LivecellRuntime>()
        .expect("the page runtime is available either way");

    running.shutdown().await.expect("shutdown livecell");
}

/// 归址证据：token 前缀必须是 host 报告的 incarnation 标签，进程换代之后旧 token
/// 才解析不到任何存活进程。没有 host 注入这一层，前缀就退化成纯随机。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_tokens_carry_the_incarnation_the_host_reported() {
    let pinned = plugin();
    let pinned_runtime = pinned.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(pinned)
        .boot()
        .await
        .expect("boot the clustered host");
    let token = mint_token(&pinned_runtime).await;
    running
        .shutdown()
        .await
        .expect("shutdown the clustered host");

    assert_eq!(token.len(), 48, "{token}");
    assert_eq!(&token[..16], const_hex::encode(PINNED_TAG), "{token}");

    let local = plugin();
    let local_runtime = local.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::single_process().installed())
        .plugin(local)
        .boot()
        .await
        .expect("boot the single process host");
    let token = mint_token(&local_runtime).await;
    running
        .shutdown()
        .await
        .expect("shutdown the single process host");

    assert_eq!(token.len(), 32, "{token}");
}

/// Pinned 放置下任何进程都可能成为 owner：接不了公开连接的进程铸造的 token
/// 对全集群永远失效，因此显式开启的转发必须在 build 期就把进程拒停。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forward_without_public_connections_fails_the_boot_closed() {
    let timeline = timeline();
    let boot = PluginHarness::new()
        .config_override("livecell.forward.enabled", serde_json::json!(true))
        .state(
            ScriptedMesh::clustered()
                .without_public_connections()
                .installed(),
        )
        .plugin(Neighbour(timeline.clone()))
        .plugin(plugin())
        .boot()
        .await;

    let error = match boot {
        Ok(mut running) => {
            running.shutdown().await.ok();
            panic!("a host without public connections must not start livecell forward");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("PUBLIC_CONNECTIONS"), "{error}");
    assert!(error.contains("livecell.forward"), "{error}");
    assert_eq!(
        timeline.lock().expect("timeline").as_slice(),
        ["neighbour.build"],
        "build 期拒绝必须停在任何 plugin start 之前"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_forward_without_public_connections_boots_without_a_forwarder() {
    let mut running = PluginHarness::new()
        .state(
            ScriptedMesh::clustered()
                .without_public_connections()
                .installed(),
        )
        .plugin(plugin())
        .boot()
        .await
        .expect("auto forward on a backend process boots");

    assert!(running.state::<LivecellForward>().is_none());
    running.shutdown().await.expect("shutdown livecell");
}

/// 命令进程读的是服务进程的部署配置，又总是不接公开连接：显式开启的转发在这里按关闭处理，
/// 否则写了 `forward.enabled = true` 的应用一条启动档命令都跑不了。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_process_boots_without_a_forwarder_when_forward_is_forced_on() {
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", serde_json::json!(true))
        .state(kxed_core::command::CommandProcess)
        .state(
            ScriptedMesh::clustered()
                .without_public_connections()
                .installed(),
        )
        .plugin(plugin())
        .boot()
        .await
        .expect("a command process ignores the serving process's forward switch");

    assert!(running.state::<LivecellForward>().is_none());
    running
        .require_state::<LivecellRuntime>()
        .expect("commands still reach the page runtime");
    running.shutdown().await.expect("shutdown livecell");
}

/// N>1 进程漏注入 mesh 就会拿到本地实现：page 只在本进程可见，归属其他进程的
/// 请求全部 NoRoute，没有任何信号。build 期必须拒停而不是静默退化成单进程。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clustered_process_without_an_installed_mesh_fails_the_boot_closed() {
    let timeline = timeline();
    let boot = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(Neighbour(timeline.clone()))
        .plugin(plugin())
        .boot()
        .await;

    let error = match boot {
        Ok(mut running) => {
            running.shutdown().await.ok();
            panic!("a clustered process must not fall back to the single process mesh");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("InstalledLivecellMesh"), "{error}");
    assert_eq!(
        timeline.lock().expect("timeline").as_slice(),
        ["neighbour.build"],
        "build 期拒绝必须停在任何 plugin start 之前"
    );
}

/// 同一个进程既报告 clustered 又拿到真实 mesh 时守卫不能误伤，否则 N>1 根本起不来。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clustered_process_with_an_installed_mesh_still_boots() {
    let mut running = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .state(ScriptedMesh::clustered().installed())
        .plugin(plugin())
        .boot()
        .await
        .expect("a clustered process with a real mesh boots");
    running
        .shutdown()
        .await
        .expect("shutdown the clustered host");
}

/// N=1 进程没有注入 mesh 是正常部署，守卫不能把它也拒停。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_single_process_without_an_installed_mesh_still_boots() {
    let mut running = PluginHarness::new()
        .topology(ProcessTopology::single_process())
        .plugin(plugin())
        .boot()
        .await
        .expect("a single process without a mesh boots");
    running
        .shutdown()
        .await
        .expect("shutdown the single process host");
}

/// rollback 证据：Livecell 已经完成 start 之后邻居失败，它必须被回收到排干状态，
/// 而不是把一个还在接受挂载的 page runtime 留在失败的进程里。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_failure_behind_livecell_rolls_the_page_runtime_back() {
    let timeline = timeline();
    let livecell = plugin();
    let runtime = livecell.runtime();
    let boot = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(Neighbour(timeline.clone()))
        .plugin(livecell)
        .plugin(FailAfterLivecell)
        .boot()
        .await;

    match boot {
        Ok(mut running) => {
            running.shutdown().await.ok();
            panic!("the scripted start failure must fail the boot");
        }
        Err(error) => assert!(
            error.to_string().contains("scripted start failure"),
            "{error}"
        ),
    }

    assert_eq!(
        timeline.lock().expect("timeline").as_slice(),
        ["neighbour.build", "neighbour.start", "neighbour.shutdown"]
    );
    assert_eq!(
        runtime
            .mount("/probe", None, Viewer::anonymous())
            .await
            .err(),
        Some(MountError::Draining)
    );
}

/// shutdown 证据：`livecell-page-sweep` 与 `livecell-attach-reaper` 属于本 plugin
/// 的 task group，shutdown 必须在 harness 的超时内 join 完它们并排干 page runtime。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_joins_the_plugin_tasks_and_drains_the_page_runtime() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .boot()
        .await
        .expect("boot livecell");
    mint_token(&runtime).await;

    running
        .shutdown()
        .await
        .expect("shutdown joins plugin tasks");

    assert!(running.is_shutdown());
    assert_eq!(
        runtime
            .mount("/probe", None, Viewer::anonymous())
            .await
            .err(),
        Some(MountError::Draining)
    );
}
