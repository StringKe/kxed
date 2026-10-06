use crate::support::Fixture;
use kxed_plugin_templates::{Templates, TemplatesPlugin};
use std::time::{Duration, Instant};

/// 文件事件经 FSEvents 或 inotify 异步送达，按守护上限轮询而不是固定等待。
const EVENT_LIMIT: Duration = Duration::from_secs(55);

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
    assert_eq!(templates.render("page.html", ()).unwrap().0, "v1");

    fixture.write("page.html", "v2");
    fixture.write("added.html", "{% include \"page.html\" %}!");
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let page = templates.render("page.html", ()).unwrap().0;
        if page == "v2" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the edit never became visible: {page}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(templates.render("added.html", ()).unwrap().0, "v2!");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_autoreload_compiled_templates_are_kept() {
    let fixture = Fixture::new(&[("page.html", "v1")]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    assert_eq!(templates.render("page.html", ()).unwrap().0, "v1");
    fixture.write("page.html", "v2");
    assert_eq!(templates.render("page.html", ()).unwrap().0, "v1");
    running.shutdown().await.unwrap();
}
