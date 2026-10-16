use super::{Notes, MAX_NOTES, MAX_TITLE_CHARS};
use kxed::plugins::livecell::fly::{ActionTarget, ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::livecell::LivecellPlugin;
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
    notes
        .apply_action(
            "rename",
            &ActionTarget::Record(1),
            &json!({"title": "Renamed"}),
        )
        .unwrap();
    notes
        .apply_action(
            "append_suffix",
            &ActionTarget::Bulk(vec![1, 2]),
            &json!({"suffix": "x"}),
        )
        .unwrap();
    assert_eq!(titles(&notes), [json!("Renamed x"), json!("Second note x")]);

    notes
        .apply_action("add_sample", &ActionTarget::Page, &Value::Null)
        .unwrap();
    assert_eq!(notes.data().rows[2]["title"], "Sample note 3");

    assert!(notes
        .apply_action(
            "rename",
            &ActionTarget::Bulk(vec![1]),
            &json!({"title": "no"})
        )
        .is_err());
    assert!(notes
        .apply_action(
            "append_suffix",
            &ActionTarget::Bulk(vec![1, 42]),
            &json!({"suffix": "y"})
        )
        .is_err());
    assert_eq!(
        titles(&notes)[..2],
        [json!("Renamed x"), json!("Second note x")]
    );
}

#[test]
fn action_authorization_requires_an_existing_record() {
    let notes = Notes::seed();
    let viewer = Viewer::default();
    block(async {
        assert!(notes
            .authorize_action(&viewer, "add_sample", None)
            .await
            .unwrap());
        assert!(notes
            .authorize_action(&viewer, "rename", Some(&1))
            .await
            .unwrap());
        assert!(!notes
            .authorize_action(&viewer, "rename", Some(&42))
            .await
            .unwrap());
        assert!(!notes
            .authorize_action(&viewer, "delete_all", None)
            .await
            .unwrap());
    });
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_export_action_queues_a_task_once_livecell_has_started() {
    let plugin = LivecellPlugin::new();
    let notes = Notes::seed().with_app(plugin.app_ctx());
    let viewer = Viewer::default();
    let early = notes
        .run_action(&viewer, "export", &ActionTarget::Page, &Value::Null)
        .await
        .unwrap_err();
    assert_eq!(early.kind(), ResourceErrorKind::Failed);

    let app = TestApp::start(App::new().provide(notes.clone()).plugin(plugin))
        .await
        .unwrap();
    let exported = notes.export().await.unwrap().output().await.unwrap();
    assert_eq!(exported, 2);
    assert_eq!(titles(&notes).last(), Some(&json!("Export of 2 notes")));
    app.shutdown().await.unwrap();
}

#[test]
fn anonymous_growth_is_bounded() {
    let notes = Notes::seed();
    for _ in 0..MAX_NOTES + 10 {
        notes
            .apply_action("add_sample", &ActionTarget::Page, &Value::Null)
            .unwrap();
    }
    assert_eq!(notes.data().rows.len(), MAX_NOTES);
    let newest = notes.data().rows.last().unwrap()["id"].as_u64().unwrap();
    let suffix = json!({"suffix": "x".repeat(MAX_TITLE_CHARS)});
    assert!(notes
        .apply_action("append_suffix", &ActionTarget::Bulk(vec![newest]), &suffix)
        .is_err());
    assert_eq!(
        notes.data().rows.last().unwrap()["title"],
        json!(format!("Sample note {newest}"))
    );
}
