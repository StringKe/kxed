use crate::support::Fixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::templates::{Templates, TemplatesPlugin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 后台线程按间隔复查，改动在下一次复查之后的渲染里生效；等它出现，上限 `EVENT_LIMIT`。
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let waited = tokio::time::timeout(EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    waited
        .await
        .unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT"));
}

fn renders(templates: &Templates, name: &str, expected: &str) -> bool {
    templates
        .render(name, ())
        .is_ok_and(|page| page.body() == expected)
}

/// 改动与新增的模板不等文件系统事件，复查之后的渲染就看到新内容。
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
    until("the edit reaches the include", || {
        renders(&templates, "added.html", "v2!")
    })
    .await;
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2");
    running.shutdown().await.unwrap();
}

/// start 之后、第一次渲染之前的改动同样触发重建；`with_env` 每建一次 `Environment` 调用一次，没有改动时不重建。
#[tokio::test]
async fn an_edit_before_the_first_render_rebuilds_the_environment() {
    let fixture = Fixture::new(&[("page.html", "v1")]);
    let built = Arc::new(AtomicUsize::new(0));
    let counter = built.clone();
    let plugin = TemplatesPlugin::new().with_env(move |env| {
        let generation = counter.fetch_add(1, Ordering::SeqCst) + 1;
        env.add_global("generation", generation);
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

    fixture.write("page.html", "v2 {{ generation }}");
    let templates = running.require_state::<Templates>().unwrap();
    until("the edit rebuilds the environment", || {
        renders(&templates, "page.html", "v2 2") && built.load(Ordering::SeqCst) == 2
    })
    .await;
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v2 2");
    assert_eq!(
        built.load(Ordering::SeqCst),
        2,
        "an unchanged directory is not rebuilt"
    );
    running.shutdown().await.unwrap();
}
