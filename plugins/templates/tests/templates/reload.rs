use crate::support::Fixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugin_templates::{Templates, TemplatesPlugin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test]
async fn autoreload_picks_up_edited_and_new_templates() {
    let fixture = Fixture::new(&[("page.html", "v1")]);
    let mut running = fixture
        .harness()
        .config_override("templates.autoreload", true)
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v1");

    fixture.write("page.html", "v2");
    fixture.write("added.html", "{% include \"page.html\" %}!");
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let page = templates.render("page.html", ()).unwrap().into_body();
        if page == "v2" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the edit never became visible: {page}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(templates.render("added.html", ()).unwrap().body(), "v2!");
    running.shutdown().await.unwrap();
}

/// 启动后、第一次渲染之前的改动也会触发重建：watcher 在 start 返回前已注册。
/// `with_env` 每建一次 `Environment` 调用一次，第二次只能来自 watcher 记下的这次改动。
#[tokio::test]
async fn autoreload_watches_the_directory_before_the_first_render() {
    let fixture = Fixture::new(&[("page.html", "v1")]);
    let built = Arc::new(AtomicUsize::new(0));
    let counter = built.clone();
    let plugin = TemplatesPlugin::new().with_env(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let mut running = fixture
        .harness()
        .config_override("templates.autoreload", true)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    assert_eq!(
        built.load(Ordering::SeqCst),
        1,
        "start builds the environment"
    );

    fixture.write("page.html", "v2");
    let templates = running.require_state::<Templates>().unwrap();
    let deadline = Instant::now() + EVENT_LIMIT;
    while built.load(Ordering::SeqCst) < 2 {
        assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
        assert!(
            Instant::now() < deadline,
            "the edit made before the first render never triggered a rebuild"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
    running.shutdown().await.unwrap();
}
