use super::*;
use crate::checked_in_site;
use crate::library::{nav, DemoBlock};
use crate::pages::docs::DocPage;
use kxed::plugins::livecell::{LivecellPlugin, LivecellRuntime, Viewer};
use kxed::serde_json::json;
use kxed::testing::{PluginHarness, RunningPluginHarness};
use std::collections::HashMap;

#[test]
fn registered_names_are_unique_and_every_source_is_found() {
    let mut names = HashSet::new();
    for demo in all() {
        assert!(names.insert(demo.name), "{} is registered twice", demo.name);
        let (topic, name) = demo.name.split_once('/').expect("<主题>/<名字>");
        assert!(
            [topic, name].iter().all(|part| !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')),
            "{} is not lowercase kebab-case",
            demo.name
        );
        assert!(
            !demo.source().is_empty(),
            "{} has no source between its markers",
            demo.name
        );
    }
}

fn library_showing(body: &str) -> Library {
    Library::build(
        vec![("docs/a.md".into(), format!("# A\n\n{body}\n"))],
        &nav(&[("教程", &[("组", &[("docs/a.md", "a")])])]),
        "https://github.com/o/r".into(),
    )
}

#[test]
fn startup_rejects_unknown_names_changed_code_and_repeated_demos() {
    let source = find("sdui/buttons").expect("registered").source();
    let block = |name: &str, code: &str| format!("```rust,ignore demo={name}\n{code}\n```\n");
    assert!(verify(&library_showing(&block("sdui/buttons", &source))).is_ok());
    let unknown =
        verify(&library_showing(&block("sdui/missing", &source))).expect_err("unknown name");
    assert!(unknown.contains("sdui/missing"), "{unknown}");
    let changed = verify(&library_showing(&block("sdui/buttons", "fn other() {}")))
        .expect_err("changed code");
    assert!(changed.contains("differs"), "{changed}");
    let twice = format!(
        "{}{}",
        block("sdui/buttons", &source),
        block("sdui/buttons", &source)
    );
    assert!(verify(&library_showing(&twice))
        .expect_err("repeat")
        .contains("twice"));
}

#[test]
fn every_registered_demo_is_shown_by_a_published_document() {
    let site = checked_in_site();
    let shown: HashSet<&str> = site
        .library
        .pages()
        .iter()
        .flat_map(|doc| doc.demos.iter().map(|block| block.name.as_str()))
        .collect();
    let orphans: Vec<_> = all()
        .map(|demo| demo.name)
        .filter(|name| !shown.contains(name))
        .collect();
    assert!(
        orphans.is_empty(),
        "no published document shows: {orphans:#?}"
    );
}

/// 同一页里多个示例同时存在时，字段名与元素 id 都不能重名，否则一个示例的事件会落到另一个身上。
#[test]
fn rendered_previews_do_not_share_field_names_or_ids() {
    let blocks: Vec<DemoBlock> = all()
        .map(|demo| DemoBlock {
            name: demo.name.to_owned(),
            code: String::new(),
        })
        .collect();
    let host = Host::open(&blocks, &checked_in_site().backend);
    let mut owners: HashMap<String, &str> = HashMap::new();
    for demo in all() {
        let html = host
            .render(demo.name, RenderCtx::new("preview", 0))
            .into_string();
        assert!(!html.is_empty(), "{} renders nothing", demo.name);
        for attribute in ["id=\"", "data-livecell-bind=\"", " name=\""] {
            for value in html
                .split(attribute)
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
            {
                let key = format!("{attribute}{value}");
                if let Some(first) = owners.insert(key.clone(), demo.name) {
                    assert_eq!(
                        first, demo.name,
                        "{key} appears in both {first} and {}",
                        demo.name
                    );
                }
            }
        }
    }
}

#[test]
fn demo_masks_have_input_slots_and_no_native_form_picker_inputs_remain() {
    let blocks: Vec<DemoBlock> = all()
        .map(|demo| DemoBlock {
            name: demo.name.to_owned(),
            code: String::new(),
        })
        .collect();
    let host = Host::open(&blocks, &checked_in_site().backend);
    for demo in all() {
        let html = host
            .render(demo.name, RenderCtx::new("preview", 0))
            .into_string();
        for forbidden in [
            "type=\"date\"",
            "type=\"datetime-local\"",
            "type=\"time\"",
            "type=\"color\"",
            "type=\"range\"",
            "type=\"number\"",
        ] {
            assert!(
                !html.contains(forbidden),
                "{} still renders native {forbidden}",
                demo.name
            );
        }
        for pattern in html
            .split("data-livecell-mask=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
        {
            let mut chars = pattern.chars();
            let mut has_slot = false;
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    chars.next();
                } else if matches!(ch, '9' | 'a' | '*') {
                    has_slot = true;
                    break;
                }
            }
            assert!(
                has_slot,
                "{} declares MaskInput with zero input slots: {pattern}",
                demo.name
            );
        }
    }
}

pub(super) async fn document() -> (LivecellRuntime, RunningPluginHarness) {
    let site = checked_in_site();
    let plugin = LivecellPlugin::new()
        .page("/docs/{*path}", move || DocPage::new(site.clone()))
        .expect("page registers");
    let runtime = plugin.runtime();
    let running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(plugin)
        .boot()
        .await
        .expect("harness boots");
    (runtime, running)
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_demo_on_a_document_page_answers_its_own_events_and_keeps_its_state() {
    let (runtime, mut running) = document().await;
    let mut page = runtime
        .test(
            "/docs/reference/livecell/page-lifecycle",
            Viewer::anonymous(),
        )
        .await
        .expect("mounts");
    page.assert_see("<span>3</span>");
    page.call("counter_add", [])
        .await
        .expect("handled by the counter");
    page.call("counter_add", [])
        .await
        .expect("handled by the counter");
    page.assert_see("<span>5</span>");
    page.call("counter_reset", [])
        .await
        .expect("handled by the counter");
    page.assert_see("<span>0</span>");
    let stranger = page.call("nobody_listens", []).await;
    assert!(
        stranger.is_err()
            || page
                .response()
                .is_some_and(|response| response.error.is_some())
    );
    running.shutdown().await.expect("harness stops");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn components_gallery_mounts_filters_and_handles_chart_and_overlay_events() {
    use crate::pages::components::{catalog, ComponentsPage};
    for name in catalog::all_demo_names() {
        assert!(find(name).is_some(), "gallery lists unknown demo {name}");
    }
    let site = checked_in_site();
    let plugin = LivecellPlugin::new()
        .page("/components", move || ComponentsPage::new(site.clone()))
        .expect("register /components");
    let runtime = plugin.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(plugin)
        .boot()
        .await
        .expect("harness boots");
    let mut page = runtime
        .test("/components", Viewer::anonymous())
        .await
        .expect("mount /components");
    page.assert_see("SDUI 全组件实时展厅");
    page.assert_see("data-livecell-island-kind=\"kxed.echarts\"");
    page.assert_see("data-livecell-island-kind=\"kxed.heatmap-overlay\"");
    page.call("gallery_filter:charts", [])
        .await
        .expect("filter to charts group");
    page.assert_see("图表与热力图");
    page.call("overlay_mode_reach", [])
        .await
        .expect("switch overlay to reach mode");
    page.assert_see("\"mode\":\"reach\"");
    running.shutdown().await.expect("harness stops");
}
