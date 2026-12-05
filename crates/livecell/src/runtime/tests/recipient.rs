use super::connection::connect_attached;
use super::session::{message, Subscribed};
use super::*;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast::error::TryRecvError;

fn user(subject: &str) -> Viewer {
    Viewer::authenticated(subject.to_string()).with_guard("user")
}

async fn connected(runtime: &LivecellRuntime, viewer: &Viewer, event: &str) -> ConnectedPage {
    let mounted = runtime
        .mount("/notifications", None, viewer.clone())
        .await
        .unwrap();
    connect_attached(
        runtime,
        message(&mounted, ClientKind::Connect, event),
        viewer,
    )
    .await
}

fn rendered(page: &mut ConnectedPage) -> String {
    loop {
        let push = page.receiver.try_recv().expect("a notification push");
        if !push.applies_to(&page.page) {
            continue;
        }
        if let Some(Effect::Morph { html, .. }) = push.effect() {
            return html;
        }
    }
}

#[tokio::test]
async fn notify_reaches_every_session_of_the_recipient_and_no_one_else() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let signed_in = user("alice")
        .with_tenant("acme")
        .with_auth_session("secret");
    let mut laptop = connected(&runtime, &signed_in, "connect-laptop").await;
    let mut phone = connected(&runtime, &user("alice"), "connect-phone").await;
    let mut bob = connected(&runtime, &user("bob"), "connect-bob").await;
    let admin = Viewer::authenticated("alice").with_guard("admin");
    let mut staff = connected(&runtime, &admin, "connect-staff").await;

    let written = runtime
        .notify_viewer(&user("alice"), ("success", "Export ready"))
        .await
        .unwrap();

    assert_eq!(
        written, 2,
        "tenant and auth session do not narrow the match"
    );
    assert!(rendered(&mut laptop).contains("Export ready"));
    assert!(rendered(&mut phone).contains("Export ready"));
    for other in [&mut bob, &mut staff] {
        assert!(matches!(
            other.receiver.try_recv(),
            Err(TryRecvError::Empty)
        ));
    }
    let nobody = runtime
        .notify_viewer(&user("carol"), ("info", "hi"))
        .await
        .unwrap();
    assert_eq!(nobody, 0);
}

#[tokio::test]
async fn the_recipient_index_follows_sessions_as_they_come_and_go() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let mount = |viewer: Viewer| runtime.mount("/notifications", None, viewer);
    let laptop = mount(user("alice")).await.unwrap();
    let phone = mount(user("alice")).await.unwrap();
    let bob = mount(user("bob")).await.unwrap();
    let indexed = || runtime.inner.sessions.read().unwrap().indexed_sessions();
    assert_eq!(indexed(), 3);

    runtime.inner.remove_page(&laptop.session, &laptop.page);
    assert_eq!(indexed(), 2);
    assert_eq!(
        runtime.inner.sessions_of(&user("alice")),
        vec![phone.session.clone()]
    );
    runtime.inner.remove_page(&phone.session, &phone.page);
    let alice = user("alice");
    let gone = runtime.notify_viewer(&alice, ("info", "gone"));
    assert_eq!(gone.await.unwrap(), 0);
    assert_eq!(runtime.inner.sessions_of(&user("bob")), vec![bob.session]);
    assert_eq!(indexed(), 1);
}

#[tokio::test]
async fn notify_rejects_anonymous_recipients_and_oversized_notifications() {
    let runtime = LivecellRuntime::default();
    let anonymous = runtime
        .notify_viewer(&Viewer::anonymous().with_guard("user"), ("info", "hi"))
        .await;
    assert_eq!(anonymous, Err(RuntimeError::InvalidNotification));
    let oversized = runtime
        .notify_viewer(&user("alice"), ("info", "x".repeat(32 * 1024)))
        .await;
    assert!(
        matches!(
            oversized,
            Err(RuntimeError::ResourceLimit {
                resource: "notification bytes",
                ..
            })
        ),
        "{oversized:?}"
    );
}

type Relayed = Arc<Mutex<Vec<(Option<String>, Option<String>, String)>>>;

#[tokio::test]
async fn notify_hands_the_recipient_to_the_cluster_relay_and_relayed_notifications_stay_local() {
    let runtime = LivecellRuntime::default();
    runtime.page("/notifications", || Subscribed).unwrap();
    let relayed = Relayed::default();
    let seen = relayed.clone();
    runtime.set_cluster_relay(crate::ClusterRelay::new(|_| {}).with_notify(
        move |to, _level, message| {
            let to = (
                to.guard().map(str::to_string),
                to.subject().map(str::to_string),
            );
            seen.lock().unwrap().push((to.0, to.1, message.to_string()));
        },
    ));
    let mut page = connected(&runtime, &user("alice"), "connect-relay").await;

    assert_eq!(
        runtime
            .notify_viewer(&user("alice"), ("info", "sent"))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        *relayed.lock().unwrap(),
        vec![(
            Some("user".to_string()),
            Some("alice".to_string()),
            "sent".to_string()
        )]
    );
    assert!(rendered(&mut page).contains("sent"));

    assert_eq!(
        runtime
            .notify_relayed(&user("alice"), "info", "from a peer")
            .unwrap(),
        1
    );
    assert_eq!(
        relayed.lock().unwrap().len(),
        1,
        "a relayed notification is not fanned out again"
    );
    assert!(rendered(&mut page).contains("from a peer"));
}
