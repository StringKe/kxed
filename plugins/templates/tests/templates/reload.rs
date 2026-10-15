use crate::support::Fixture;
use kxed_plugin_templates::{Templates, TemplatesPlugin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 渲染前按目录内容复查，改动与新增的模板在写完后的下一次渲染就生效，不等文件系统事件。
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
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
    assert_eq!(templates.render("added.html", ()).unwrap().body(), "v2!");
    running.shutdown().await.unwrap();
}

/// start 之后、第一次渲染之前的改动同样触发重建；`with_env` 每建一次 `Environment` 调用一次，没有改动时不重建。
#[tokio::test]
async fn an_edit_before_the_first_render_rebuilds_the_environment() {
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
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
    assert_eq!(built.load(Ordering::SeqCst), 2, "the edit rebuilds once");
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
    assert_eq!(
        built.load(Ordering::SeqCst),
        2,
        "an unchanged directory is not rebuilt"
    );
    running.shutdown().await.unwrap();
}
