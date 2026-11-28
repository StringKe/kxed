use super::support::Notes;
use crate::{RelationPages, ResourceAccess, ResourceRoutes, ACTION_DELETE, ACTION_SAVE};
use kxed_livecell_sdui::{Effect, LivecellRuntime, MountError, MountReason, Viewer};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn runtime_for(first: &Notes, second: &Notes) -> LivecellRuntime {
    let first = first.clone();
    let second = second.clone();
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        move |owner: u64| match owner {
            10 => first.clone(),
            20 => second.clone(),
            _ => Notes::default(),
        },
    )
    .register(&runtime)
    .unwrap();
    runtime
}

#[tokio::test]
async fn related_crud_keeps_the_owner_in_service_operations_and_navigation() {
    let first = Notes::seed();
    let second = Notes::seed();
    let runtime = runtime_for(&first, &second);
    let viewer = Viewer::anonymous();
    let mut list = runtime
        .test("/projects/10/notes", viewer.clone())
        .await
        .unwrap();
    list.assert_see("/projects/10/notes/create")
        .assert_see("/projects/10/notes/2/edit")
        .assert_dont_see("href=\"/notes/");

    let mut edit = runtime
        .test("/projects/10/notes/2/edit", viewer.clone())
        .await
        .unwrap();
    let saved = edit
        .set("field:title", "Owned by ten")
        .set("field:project", 20)
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(saved.error, None);
    assert_eq!(first.titles(), ["First note", "Owned by ten"]);
    assert_eq!(second.titles(), ["First note", "Second note"]);

    let view = runtime
        .mount("/projects/10/notes/2", None, viewer.clone())
        .await
        .unwrap();
    assert!(view.html.__rendered().contains("Owned by ten"));
    assert!(view.html.__rendered().contains("/projects/10/notes/2/edit"));
    let mut create = runtime
        .test("/projects/10/notes/create", viewer.clone())
        .await
        .unwrap();
    let created = create
        .set("field:title", "Third for ten")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(created.error, None);
    assert!(created
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Navigate { url } if url == "/projects/10/notes")));
    assert_eq!(
        first.titles(),
        ["First note", "Owned by ten", "Third for ten"]
    );

    let deleted = list.call(ACTION_DELETE, [json!("1")]).await.unwrap();
    assert_eq!(deleted.error, None);
    assert_eq!(first.titles(), ["Owned by ten", "Third for ten"]);
    assert_eq!(second.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn related_pages_recheck_revoked_owner_access_on_events_and_remount() {
    let first = Notes::seed();
    let second = Notes::seed();
    second.set_access(ResourceAccess::none());
    let viewer = Viewer::authenticated("alice").with_tenant("acme");
    first.require_viewer(viewer.clone());
    let runtime = runtime_for(&first, &second);
    let mut edit = runtime
        .test("/projects/10/notes/2/edit", viewer.clone())
        .await
        .unwrap();
    let denied = runtime
        .mount("/projects/20/notes/2/edit", None, viewer.clone())
        .await
        .unwrap();
    assert!(!denied.html.__rendered().contains("Second note"));
    assert!(denied
        .html
        .__rendered()
        .contains("permission to view or change these records"));

    first.set_access(ResourceAccess::none());
    let response = edit
        .set("field:title", "forged")
        .call(ACTION_SAVE, [])
        .await
        .unwrap();
    assert_eq!(response.error, None);
    assert_eq!(first.titles(), ["First note", "Second note"]);
    assert!(response.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("permission to view or change these records") && !html.contains("Second note"))));

    let remounted = edit
        .remount_on(&runtime, "/projects/10/notes/2/edit")
        .await
        .unwrap();
    remounted
        .assert_see("permission to view or change these records")
        .assert_dont_see("Second note");
    assert_eq!(first.mounts(), [MountReason::Initial]);
}

#[tokio::test]
async fn related_form_recovery_retains_input_and_suppresses_one_shot_effects() {
    let first = Notes::seed();
    let runtime = runtime_for(&first, &Notes::seed());
    let viewer = Viewer::anonymous();
    let mut create = runtime
        .test("/projects/10/notes/create", viewer)
        .await
        .unwrap();
    let recovered = create
        .set("field:title", "Recovered title")
        .remount_on(&runtime, "/projects/10/notes/create")
        .await
        .unwrap();
    assert_eq!(recovered.restored(), 1);
    recovered
        .assert_see("Recovered title")
        .assert_see("/projects/10/notes");
    assert_eq!(first.mounts(), [MountReason::Initial, MountReason::Remount]);
    assert_eq!(first.drafts(), 1);
    assert_eq!(first.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn binding_encodes_each_parent_parameter_and_uses_the_related_id_parameter() {
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/tenants/{tenant}/projects/{project}/notes").with_id_param("note"),
        "project",
        move |project: String| {
            assert_eq!(project, "group/A% one");
            notes.clone()
        },
    )
    .register(&runtime)
    .unwrap();
    let base = "/tenants/acme%20inc/projects/group%2FA%25%20one/notes";
    for suffix in ["", "/create", "/2", "/2/edit"] {
        let page = runtime
            .mount(&format!("{base}{suffix}"), None, Viewer::anonymous())
            .await
            .unwrap();
        assert!(page.html.__rendered().contains(base));
        assert!(!page.html.__rendered().contains("{tenant}"));
        assert!(!page.html.__rendered().contains("{project}"));
        if suffix.starts_with("/2") {
            assert!(page.html.__rendered().contains("Second note"));
        }
    }
}

#[tokio::test]
async fn malformed_owner_never_constructs_a_service_or_dispatches_mutations() {
    let runtime = LivecellRuntime::default();
    let constructed = Arc::new(AtomicUsize::new(0));
    let count = constructed.clone();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        move |_: u64| {
            count.fetch_add(1, Ordering::Relaxed);
            Notes::seed()
        },
    )
    .register(&runtime)
    .unwrap();
    let viewer = Viewer::anonymous();
    let mut page = runtime
        .test("/projects/no-number/notes/create", viewer)
        .await
        .unwrap();
    page.assert_see("The link does not say which record to open");
    page.submit(ACTION_SAVE).await.unwrap();
    assert_eq!(constructed.load(Ordering::Relaxed), 0);

    for (base, owner) in [
        ("/projects/{id}/notes", "id"),
        ("/projects/notes", "project"),
        ("/projects/{project}/notes", ""),
    ] {
        let invalid = LivecellRuntime::default();
        assert_eq!(
            RelationPages::new(ResourceRoutes::new(base), owner, |_: u64| Notes::seed())
                .register(&invalid),
            Err(MountError::InvalidPath)
        );
        assert!(invalid.paths().is_empty());
    }
}
