use super::{message, run, token, upgrade};
use kxed::serde_json::Value;

#[test]
fn notice_is_stored_once_and_only_in_the_target_inbox() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        let (status, socket) = upgrade(&running, "/ws", Some(&token::user("1001"))).await;
        assert_eq!(status, 101);
        let mut socket = socket.unwrap();
        socket.recv_binary().await.unwrap();
        let response = operator
            .post_json("/notify/1001", &message("stored notice"))
            .await;
        response.assert_status(200);
        let id = response.text();
        let pushed: Value = socket.recv_json().await.unwrap();
        assert_eq!(pushed["kind"], "kxed.notification");
        assert_eq!(pushed["body"]["id"], id);
        for _ in 0..2 {
            let response = operator.get("/notify/1001").await;
            response.assert_status(200);
            let page: Value = response.json();
            let rows = page["data"].as_array().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["id"], id);
            assert_eq!(rows[0]["body"]["text"], "stored notice");
        }
        let response = operator.get("/notify/another-recipient").await;
        response.assert_status(200);
        let page: Value = response.json();
        assert!(page["data"].as_array().unwrap().is_empty());
        drop(socket);
        running.shutdown().await.unwrap();
    });
}
