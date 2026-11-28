//! 发货通知：站内信落库，邮件经应用自建的 `mail` 通道发出；永久拒收进 notify 的死信。

use super::{first_mail, smtp_server, start, Replies, ACCEPT, JWT_KEY};
use crate::access;
use kxed::net::Uid;
use kxed::plugins::notify::NotifyStore;
use kxed::prelude::*;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_shipped_order_lands_in_the_inbox_and_is_mailed_through_the_mail_channel() {
    let (address, inbox) = smtp_server(ACCEPT).await;
    let app = start(address).await;
    let token = access::sign(JWT_KEY, "5", "ada@example.com").unwrap();
    app.client()
        .with_token(&token)
        .post("/orders/42/shipped")
        .await
        .assert_status(202);

    let delivered = first_mail(&inbox).await;
    assert!(delivered.contains("Order 42 has shipped"), "{delivered}");
    assert!(delivered.contains("ada@example.com"), "{delivered}");
    assert!(
        delivered.contains("<notify-"),
        "a Message-ID derived from the outbox row: {delivered}"
    );
    let ada = Uid::of("user", "5");
    assert_eq!(app.notifications(&ada).unread_count().await.unwrap(), 1);
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_permanently_rejected_mail_is_dead_lettered_on_the_mail_channel() {
    let rejecting = Replies {
        rcpt: "550 no such user\r\n",
        ..ACCEPT
    };
    let (address, _) = smtp_server(rejecting).await;
    let app = start(address).await;
    let token = access::sign(JWT_KEY, "5", "nobody@example.com").unwrap();
    app.client()
        .with_token(&token)
        .post("/orders/7/shipped")
        .await
        .assert_status(202);

    let store = app.require_state::<NotifyStore>().unwrap();
    let letters = kxed::tokio::time::timeout(kxed::testing::EVENT_LIMIT, async {
        loop {
            let letters = store.dead_letters(Some("mail"), None, 10).await.unwrap();
            if !letters.is_empty() {
                return letters;
            }
            kxed::tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the rejected mail is dead-lettered");
    assert_eq!(
        letters[0].attempts, 1,
        "a permanent rejection is not retried"
    );
    assert!(
        letters[0].reason.starts_with("recipient_rejected: "),
        "{}",
        letters[0].reason
    );
    app.shutdown().await.unwrap();
}
