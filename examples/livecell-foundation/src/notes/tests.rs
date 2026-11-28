use super::{Notes, MAX_NOTES, MAX_TITLE_CHARS};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::{StatusCode, WithId};
use kxed::procedure::AppCtxProcedures;
use kxed::serde_json::{json, Value};
use kxed::testing::TestApp;
use kxed::App;
use std::future::Future;

fn block<T>(future: impl Future<Output = T>) -> T {
    kxed::tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

fn titles(notes: &Notes) -> Vec<Value> {
    notes
        .data()
        .rows
        .iter()
        .map(|row| row["title"].clone())
        .collect()
}

#[test]
fn contract_operations_change_the_shared_collection() {
    let notes = Notes::seed();
    let viewer = Viewer::default();
    block(async {
        let id = notes
            .create(&viewer, &json!({"title": "Third", "body": "b"}))
            .await
            .unwrap();
        assert_eq!(id, 3);
        notes
            .update(&viewer, &id, &json!({"title": "Renamed", "body": "c"}))
            .await
            .unwrap();
        let stored = notes.find(&viewer, &id).await.unwrap();
        assert_eq!(stored, json!({"id": 3, "title": "Renamed", "body": "c"}));
        notes.delete(&viewer, &id).await.unwrap();
        assert!(notes.find(&viewer, &id).await.is_err());
        assert!(notes.delete(&viewer, &id).await.is_err());
        assert!(notes.update(&viewer, &id, &json!({})).await.is_err());
    });
}

#[test]
fn a_duplicate_title_is_a_conflict_without_a_field() {
    let notes = Notes::seed();
    let viewer = Viewer::default();
    block(async {
        let taken = json!({"title": "First note", "body": ""});
        let error = notes.create(&viewer, &taken).await.unwrap_err();
        assert_eq!(error.kind(), ResourceErrorKind::Conflict);
        assert_eq!(error.field(), None);
        let error = notes.update(&viewer, &2, &taken).await.unwrap_err();
        assert_eq!(error.kind(), ResourceErrorKind::Conflict);
        notes.update(&viewer, &1, &taken).await.unwrap();
    });
    assert_eq!(titles(&notes), [json!("First note"), json!("Second note")]);
}

#[test]
fn actions_only_touch_their_declared_targets() {
    let notes = Notes::seed();
    notes.rename(1, "Renamed").unwrap();
    notes.append_suffix(&[1, 2], "x").unwrap();
    assert_eq!(titles(&notes), [json!("Renamed x"), json!("Second note x")]);
    assert_eq!(notes.add_sample(), 3);
    assert_eq!(notes.data().rows[2]["title"], "Sample note 3");
    assert_eq!(
        notes.rename(42, "Gone").unwrap_err().status(),
        StatusCode::NOT_FOUND
    );
    assert!(notes.append_suffix(&[1, 42], "y").is_err());
    assert_eq!(
        titles(&notes)[..2],
        [json!("Renamed x"), json!("Second note x")]
    );
}

/// 同一条标题规则经 `ctx.call` 与经 Fly modal 得到同一份字段错误：规则只写在 input 的 garde 上。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn rename_rules_live_on_the_procedure_input() {
    let notes = Notes::seed();
    let mut running = kxed::testing::PluginHarness::new()
        .state(notes.clone())
        .boot()
        .await
        .unwrap();
    let ctx = kxed::prelude::AppCtx::new(running.app_state());
    let short = ctx
        .call(
            super::procedures::rename_note,
            WithId::new(1, super::procedures::Rename { title: "ab".into() }),
        )
        .await
        .unwrap_err();
    assert_eq!(short.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(short.field_errors()[0].0, "title");
    let long = "工".repeat(MAX_TITLE_CHARS);
    ctx.call(
        super::procedures::rename_note,
        WithId::new(
            1,
            super::procedures::Rename {
                title: long.clone(),
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(titles(&notes)[0], json!(long));
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_export_action_queues_a_task_once_livecell_has_started() {
    let plugin = LivecellPlugin::new();
    let handle = plugin.app_ctx();
    let export =
        || handle.call(|app| async move { app.call(super::procedures::export_notes, ()).await });
    let early = ResourceError::from(export().await.unwrap_err());
    assert_eq!(early.kind(), ResourceErrorKind::Failed);

    let notes = Notes::seed();
    let app = TestApp::start(App::new().provide(notes.clone()).plugin(plugin))
        .await
        .unwrap();
    export().await.unwrap();
    let written = json!("Export of 2 notes");
    app.wait_until("the export note", |_| {
        titles(&notes).last() == Some(&written)
    })
    .await;
    app.shutdown().await.unwrap();
}

#[test]
fn anonymous_growth_is_bounded() {
    let notes = Notes::seed();
    for _ in 0..MAX_NOTES + 10 {
        notes.add_sample();
    }
    assert_eq!(notes.data().rows.len(), MAX_NOTES);
    let newest = notes.data().rows.last().unwrap()["id"].as_u64().unwrap();
    let error = notes
        .append_suffix(&[newest], &"x".repeat(MAX_TITLE_CHARS))
        .unwrap_err();
    assert_eq!(error.field_errors()[0].0, "suffix");
    assert_eq!(
        notes.data().rows.last().unwrap()["title"],
        json!(format!("Sample note {newest}"))
    );
}
