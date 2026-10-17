use super::{
    pages::{call, message, update},
    support::Notes,
};
use crate::{RelationPages, ResourceAccess, ResourceRoutes, ACTION_DELETE, ACTION_SAVE};
use kxed_livecell_sdui::{ClientKind, Effect, LivecellRuntime, MountError, MountReason, Viewer};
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
    let list = runtime
        .mount("/projects/10/notes", None, viewer.clone())
        .await
        .unwrap();
    assert!(list.html.__rendered().contains("/projects/10/notes/create"));
    assert!(list.html.__rendered().contains("/projects/10/notes/2/edit"));
    assert!(!list.html.__rendered().contains("href=\"/notes/"));

    let edit = runtime
        .mount("/projects/10/notes/2/edit", None, viewer.clone())
        .await
        .unwrap();
    let saved = runtime
        .handle(
            message(
                &edit,
                "save",
                edit.revision,
                vec![
                    update("field:title", json!("Owned by ten")),
                    update("field:project", json!(20)),
                ],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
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
    let create = runtime
        .mount("/projects/10/notes/create", None, viewer.clone())
        .await
        .unwrap();
    let created = runtime
        .handle(
            message(
                &create,
                "create",
                create.revision,
                vec![update("field:title", json!("Third for ten"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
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

    let deleted = runtime
        .handle(
            message(
                &list,
                "delete",
                list.revision,
                vec![],
                vec![call(ACTION_DELETE, vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .unwrap();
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
    let edit = runtime
        .mount("/projects/10/notes/2/edit", None, viewer.clone())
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
    let response = runtime
        .handle(
            message(
                &edit,
                "revoked",
                edit.revision,
                vec![update("field:title", json!("forged"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(response.error, None);
    assert_eq!(first.titles(), ["First note", "Second note"]);
    assert!(response.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("permission to view or change these records") && !html.contains("Second note"))));

    let mut request = message(&edit, "remount", response.revision, vec![], vec![]);
    request.kind = ClientKind::Remount;
    request.target = "/projects/10/notes/2/edit".into();
    let remounted = runtime
        .remount(request, &viewer, Some(&edit.session))
        .await
        .unwrap();
    assert!(remounted.response.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("permission to view or change these records") && !html.contains("Second note"))));
    assert_eq!(first.mounts(), [MountReason::Initial]);
}

#[tokio::test]
async fn related_form_recovery_retains_input_and_suppresses_one_shot_effects() {
    let first = Notes::seed();
    let runtime = runtime_for(&first, &Notes::seed());
    let viewer = Viewer::anonymous();
    let create = runtime
        .mount("/projects/10/notes/create", None, viewer.clone())
        .await
        .unwrap();
    let mut request = message(
        &create,
        "recover",
        create.revision,
        vec![update("field:title", json!("Recovered title"))],
        vec![],
    );
    request.kind = ClientKind::Remount;
    request.target = "/projects/10/notes/create".into();
    let recovered = runtime
        .remount(request, &viewer, Some(&create.session))
        .await
        .unwrap();
    assert_eq!(recovered.restored, 1);
    assert!(recovered.response.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("Recovered title") && html.contains("/projects/10/notes"))));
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
    let page = runtime
        .mount("/projects/no-number/notes/create", None, viewer.clone())
        .await
        .unwrap();
    assert!(page
        .html
        .__rendered()
        .contains("The link does not say which record to open"));
    runtime
        .handle(
            message(
                &page,
                "forged",
                page.revision,
                vec![],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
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
