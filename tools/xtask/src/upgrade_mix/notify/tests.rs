use super::super::OBSERVE_WITHIN;
use super::{
    SUBJECT,
    coverage::{
        Coverage, History,
        Version::{Head, Old},
    },
    guard, inbox, relay,
};
use crate::rooms_cluster::client::Client;
use crate::support::{evidence::Evidence, jwt::Signer};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Instant;

fn response(subject: &str, status: u16, body: &str) -> (u16, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = body.to_owned();
    let subject = subject.to_owned();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(OBSERVE_WITHIN)).unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 8192);
        }
        assert!(
            String::from_utf8(request)
                .unwrap()
                .starts_with(&format!("GET /notify/{subject} HTTP/1.1\r\n"))
        );
        write!(
            socket,
            "HTTP/1.1 {status} Probe\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    (port, server)
}

#[test]
fn missing_inbox_only_describes_the_storage_capability() {
    let client = Client::new("test");
    for status in [404, 405] {
        let (port, server) = response(SUBJECT, status, "");
        assert!(!inbox::available(&client, port, SUBJECT).unwrap());
        server.join().unwrap();
        let (port, server) = response(SUBJECT, status, "");
        assert!(inbox::read(&client, port, SUBJECT).is_err());
        server.join().unwrap();
    }
    for (status, body, valid) in [
        (200, r#"{"data": []}"#, true),
        (200, r#"{"data": [{"id": "one"}]}"#, false),
        (401, "", false),
        (500, "", false),
        (503, "", false),
    ] {
        let (port, server) = response(SUBJECT, status, body);
        let result = inbox::available(&client, port, SUBJECT);
        assert_eq!(result.is_ok(), valid, "{status}: {result:?}");
        if valid {
            assert!(result.unwrap());
        }
        server.join().unwrap();
    }
}

#[test]
fn receivers_have_distinct_subjects_and_tokens_signed_for_their_subjects() {
    let (signer, secret) = Signer::random().unwrap();
    let key = STANDARD.decode(secret).unwrap();
    let mut subjects = BTreeSet::new();
    let mut tokens = BTreeSet::new();
    for index in 0..super::super::cluster::NODES {
        let receiver = guard::Receiver::new(&signer, index).unwrap();
        let actor_id = receiver.subject.parse::<i64>().unwrap();
        assert!(actor_id > 0);
        assert_eq!(actor_id.to_string(), receiver.subject);
        assert!(subjects.insert(receiver.subject.clone()));
        assert!(tokens.insert(receiver.token.clone()));
        let (signed, signature) = receiver.token.rsplit_once('.').unwrap();
        let (_, payload) = signed.split_once('.').unwrap();
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        mac.update(signed.as_bytes());
        mac.verify_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap())
            .unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
        assert_eq!(claims["sub"], receiver.subject);
    }
}

#[test]
fn inbox_expectations_are_per_subject_and_exclude_old_push_only_posts() {
    let (signer, _) = Signer::random().unwrap();
    let client = Client::new("unused");
    let mut first = guard::Receiver::new(&signer, 0).unwrap();
    let mut second = guard::Receiver::new(&signer, 1).unwrap();
    let first_body = json!({"text": "first", "nested": {"count": 1}});
    let second_body = json!({"text": "second", "nested": {"count": 2}});
    first.record(true, "head-0", &first_body);
    first.record(false, "old-push", &json!({"text": "not persisted"}));
    second.record(true, "head-1", &second_body);
    assert_eq!(
        first.stored,
        inbox::Rows::from([("head-0".to_owned(), first_body.clone())])
    );
    assert_eq!(
        second.stored,
        inbox::Rows::from([("head-1".to_owned(), second_body.clone())])
    );
    for (receiver, id, body) in [
        (&first, "head-0", first_body),
        (&second, "head-1", second_body),
    ] {
        let page = json!({"data": [{"id": id, "body": body}], "links": {"next": null}});
        let (port, server) = response(&receiver.subject, 200, &page.to_string());
        assert_eq!(
            inbox::read(&client, port, &receiver.subject).unwrap(),
            receiver.stored
        );
        server.join().unwrap();
    }
}

#[test]
fn inbox_rejects_duplicates_across_pages_and_preserves_complete_bodies() {
    let body = json!({"text": "old", "nested": {"items": [1, 2], "present": true}});
    let page = json!({"data": [{"id": "one", "body": body}]});
    let mut rows = inbox::Rows::new();
    inbox::append(&mut rows, &page).unwrap();
    assert_eq!(rows["one"], body);
    assert!(inbox::append(&mut rows, &page).is_err());
    assert!(inbox::append(&mut inbox::Rows::new(), &json!({"data": [{"id": "two"}]})).is_err());
}

#[test]
fn relay_counter_filters_exact_metric_and_labels() {
    let text = "# TYPE kxed_notify_deliveries_total counter\n\
        kxed_notify_deliveries_total{channel=\"push\",outcome=\"delivered\"} 2\n\
        kxed_notify_deliveries_total{outcome=\"delivered\",channel=\"push\",worker=\"a,b\"} 3 123456\n\
        kxed_notify_deliveries_total{channel=\"database\",outcome=\"delivered\"} 90\n\
        kxed_notify_deliveries_total{channel=\"push\",outcome=\"unconfirmed\"} 80\n\
        kxed_notify_deliveries_total{channel=\"push\",outcome=\"offline\"} 70\n\
        kxed_notify_deliveries_total{channel=\"push\",outcome=\"failed\"} 60\n\
        kxed_notify_deliveries_total{channel=\"push-other\",outcome=\"delivered\"} 50\n\
        kxed_notify_deliveries_total{channel=\"push\",outcome=\"delivered-other\"} 40\n\
        kxed_notify_deliveries_total_extra{channel=\"push\",outcome=\"delivered\"} 30\n\
        kxed_notify_deliveries_total{channel=\"push\",other_outcome=\"delivered\"} 20\n";
    assert_eq!(relay::delivered(text).unwrap(), 5);
    assert_eq!(relay::delivered("").unwrap(), 0);
    for sample in ["-1", "NaN", "0.5", "inf"] {
        assert!(
            relay::delivered(&format!(
                "kxed_notify_deliveries_total{{channel=\"push\",outcome=\"delivered\"}} {sample}"
            ))
            .is_err()
        );
    }
    let before = BTreeMap::from([(0, 4), (1, 2), (2, 0)]);
    let after = BTreeMap::from([(0, 4), (1, 3), (2, 0)]);
    assert_eq!(relay::increments(&before, &after).unwrap(), vec![1]);
    assert!(relay::increments(&after, &before).is_err());
    assert!(relay::increments(&before, &BTreeMap::new()).is_err());
}

#[test]
fn status_requires_typed_channel_counts_without_dead_letters() {
    assert_eq!(
        relay::pending(
            &json!([{"channel": "push", "pending": 0, "oldest_pending": null, "dead_letters": 0}])
        )
        .unwrap(),
        0
    );
    assert_eq!(
        relay::pending(&json!([
            {"channel": "push", "pending": 1, "dead_letters": 0},
            {"channel": "database", "pending": 2, "dead_letters": 0},
        ]))
        .unwrap(),
        3
    );
    for invalid in [
        json!({"items": []}),
        json!([]),
        json!([{"channel": "push", "pending": 0, "dead_letters": 1}]),
        json!([{"channel": "push", "pending": "0", "dead_letters": 0}]),
        json!([{"channel": "push", "pending": 0}]),
        json!([{"channel": "push", "pending": 0, "dead_letters": 0}, {"channel": "push", "pending": 0, "dead_letters": 0}]),
    ] {
        assert!(relay::pending(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn four_pairs_are_attributed_to_relays_and_required_in_each_mixed_state() {
    let mut history = History::default();
    let mut base = Coverage::new([Old]);
    assert!(history.record(&base).is_err());
    base.record(Old, &[Old], Old);
    history.record(&base).unwrap();
    let mut mixed = Coverage::new([Old, Head]);
    mixed.record(Old, &[Head], Old);
    mixed.record(Head, &[Head], Head);
    assert!(
        !mixed.complete(),
        "POST on old cannot stand in for execution by an old relay"
    );
    assert!(!mixed.pairs().contains(&(Old, Head)));
    assert!(history.record(&mixed).is_err());
    mixed.record(Head, &[Old], Old);
    assert!(!mixed.complete());
    assert!(!mixed.pairs().contains(&(Old, Head)));
    mixed.record(Head, &[Old], Head);
    assert!(mixed.complete());
    assert_eq!(mixed.pairs().len(), 4);
    history.record(&mixed).unwrap();
    assert!(matches!(history.evidence(), Evidence::Unknown(_)));
    let mut head = Coverage::new([Head]);
    head.record(Head, &[Head], Head);
    let mut batch_only = History::default();
    batch_only.record(&base).unwrap();
    batch_only.record(&head).unwrap();
    assert!(matches!(batch_only.evidence(), Evidence::Unknown(_)));
    history.record(&head).unwrap();
    assert_eq!(history.evidence(), Evidence::Pass);
    assert!(!Coverage::new([Old, Head]).complete());
}

#[test]
fn coverage_counts_only_the_receiver_that_observed_the_notice() {
    let mut coverage = Coverage::new([Old, Head]);
    coverage.record(Old, &[Old, Head], Head);
    coverage.record(Head, &[Old, Head], Head);
    assert_eq!(
        coverage.pairs(),
        &BTreeSet::from([(Old, Head), (Head, Head)])
    );
    assert!(!coverage.complete());
    coverage.record(Head, &[Old], Old);
    assert!(!coverage.complete());
    assert!(!coverage.pairs().contains(&(Head, Old)));
    coverage.record(Head, &[Head], Old);
    assert!(coverage.complete());
}

fn websocket(ack: &'static [u8], frames: Vec<Value>) -> (u16, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(OBSERVE_WITHIN)).unwrap();
        socket.set_write_timeout(Some(OBSERVE_WITHIN)).unwrap();
        let mut ws = tungstenite::accept(socket).unwrap();
        ws.send(tungstenite::Message::binary(ack.to_vec())).unwrap();
        for frame in frames {
            ws.send(tungstenite::Message::text(frame.to_string()))
                .unwrap();
        }
        let _ = ws.read();
    });
    (port, server)
}

#[test]
fn real_websocket_requires_binding_then_checks_id_name_and_entire_body() {
    let body = json!({"text": "notice", "extra": [1, 2]});
    let frame = |id: &str, name: &str, value: Value| json!({"kind": "kxed.notification", "body": {"id": id, "name": name, "body": value}});
    for (name, value, valid) in [
        ("full_backend.notice", body.clone(), true),
        ("wrong", body.clone(), false),
        ("full_backend.notice", json!({"text": "notice"}), false),
    ] {
        let (port, server) = websocket(
            b"bound to uid and joined lobby",
            vec![
                frame("other-id", "wrong", json!({})),
                frame("id", name, value),
            ],
        );
        let deadline = Instant::now() + OBSERVE_WITHIN;
        let mut client = guard::connect(port, "test", deadline).unwrap();
        assert_eq!(
            guard::receive(&mut client, "id", &body, deadline).is_ok(),
            valid
        );
        drop(client);
        server.join().unwrap();
    }
    let (port, server) = websocket(b"not bound", Vec::new());
    assert!(guard::connect(port, "test", Instant::now() + OBSERVE_WITHIN).is_err());
    server.join().unwrap();
}
