//! 发货台的写入与推送：批量取消逐张判权限、发货并发只成一次、`orders.feed` 把变化推给发货台、发货经 `/_rpc` 只给带凭据的成员。

use super::{order, runtime, Shop};
use crate::orders::board::{announce, Board};
use futures_util::StreamExt;
use kxed::config::SecretString;
use kxed::plugins::auth::{LoginOptions, LoginStep};
use kxed::plugins::livecell::fly::ResourceContract as _;
use kxed::plugins::livecell::sdui::{current_procedures, LiveErrorKind, LiveStream, Viewer};
use kxed::plugins::livecell::AppCtxLivecell;
use kxed::serde_json::{json, Value};
use kxed::testing::EVENT_LIMIT;
use kxed::tokio;
use std::time::Duration;

const BOARD: &str = "/board-under-test";
/// 订阅缓冲只有 64 条，一直没人读时远在这个数之前就会丢帧；到了它还没丢说明丢帧没有发生。
const MOST_ANNOUNCEMENTS: usize = 1000;

async fn open_feed(shop: &Shop, viewer: &Viewer) -> LiveStream {
    let work = async {
        let owned = current_procedures().expect("inside a procedure scope");
        owned
            .procedures()
            .runner()
            .stream(viewer, "orders.feed", json!({}))
            .await
    };
    shop.run(viewer, work).await.unwrap()
}

async fn dropped(shop: &Shop) -> u64 {
    let metrics = shop.app.get("/metrics").await.text();
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_topic_subscription_drop_total "))
        .and_then(|value| value.trim().parse().ok())
        .expect("the drop counter is exported before any drop")
}

async fn call(
    shop: &Shop,
    viewer: &Viewer,
    name: &'static str,
    input: Value,
) -> Result<Value, kxed::plugins::livecell::LiveError> {
    let work = async {
        let owned = current_procedures().expect("inside a procedure scope");
        owned.procedures().call(name, input).await
    };
    shop.run(viewer, work).await
}

#[test]
fn a_bulk_cancel_checks_every_order_and_stops_at_the_first_refusal() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let first = shop.create(&bob, order("B-1", "Bob one", 10)).await;
        let second = shop.create(&bob, order("B-2", "Bob two", 20)).await;
        let third = shop.create(&alice, order("A-1", "Alice one", 30)).await;

        let cancelled = call(
            &shop,
            &bob,
            "orders.cancel",
            json!({"ids": [first, second]}),
        )
        .await;
        assert_eq!(cancelled.unwrap(), json!(2));
        assert_eq!(shop.total(&alice).await, 1);

        let spare = shop.create(&bob, order("B-3", "Bob three", 5)).await;
        let refused = call(&shop, &bob, "orders.cancel", json!({"ids": [spare, third]})).await;
        assert_eq!(refused.unwrap_err().kind(), LiveErrorKind::Forbidden);
        assert_eq!(
            shop.total(&alice).await,
            1,
            "the order before the refusal is gone, the refused one stays"
        );
        let kept = shop
            .run(&alice, shop.orders.find(&alice, &third))
            .await
            .unwrap();
        assert_eq!(kept["title"], "Alice one");

        let empty = call(&shop, &alice, "orders.cancel", json!({"ids": []}))
            .await
            .unwrap_err();
        assert_eq!(empty.kind(), LiveErrorKind::Invalid);
        assert!(empty.fields().contains_key("ids"), "{:?}", empty.fields());
        shop.shutdown().await;
    });
}

#[test]
fn shipping_the_same_order_twice_at_once_succeeds_once_and_answers_409_order_shipped() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let id = shop.create(&alice, order("A-1", "Ship me", 10)).await;
        let (left, right) = tokio::join!(
            call(&shop, &alice, "orders.ship", json!({"id": id})),
            call(&shop, &alice, "orders.ship", json!({"id": id})),
        );
        let (shipped, refused): (Vec<_>, Vec<_>) =
            [left, right].into_iter().partition(Result::is_ok);
        assert_eq!((shipped.len(), refused.len()), (1, 1));
        let error = refused.into_iter().next().unwrap().unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::Conflict);
        assert!(error.detail().contains("order_shipped"), "{error:?}");
        let again = call(&shop, &alice, "orders.ship", json!({"id": id}))
            .await
            .unwrap_err();
        assert!(again.detail().contains("order_shipped"), "{again:?}");
        shop.shutdown().await;
    });
}

/// `orders.ship` 与 `orders.cancel` 默认挂载到 `/_rpc`，无凭据的请求按 401 拒绝，带凭据的请求照常按 role 与 `OrderPolicy` 判定。
#[test]
fn the_ship_procedure_needs_a_token_on_the_rpc_endpoint() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let id = shop.create(&alice, order("A-1", "Hidden", 10)).await;
        let anonymous = shop
            .app
            .post_json("/_rpc/orders.ship", &json!({"id": id}))
            .await;
        assert_eq!(anonymous.status(), 401);
        let login = shop
            .app
            .post_json(
                "/api/login",
                &json!({"username": "alice", "password": super::PASSWORD, "tenant": "acme"}),
            )
            .await;
        let token = login.json::<Value>()["token"].as_str().unwrap().to_owned();
        let rpc = |name: &str, body: Value| {
            let request = shop
                .app
                .post_json(&format!("/_rpc/{name}"), &body)
                .with_token(&token);
            async move { request.await }
        };
        let shipped = rpc("orders.ship", json!({"id": id})).await;
        assert_eq!(shipped.status(), 200);
        let row = shop
            .run(&alice, shop.orders.find(&alice, &id))
            .await
            .unwrap();
        assert_eq!(row["shipped"], json!(true), "the call shipped the order");
        let cancelled = rpc("orders.cancel", json!({"ids": [id]})).await;
        assert_eq!(
            (cancelled.status(), cancelled.json::<Value>()),
            (200, json!(1))
        );
        shop.shutdown().await;
    });
}

#[test]
fn a_change_is_pushed_on_the_feed_and_the_board_fetches_again() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let globex = shop.viewer("carol", "globex").await;
        let mut feed = {
            let work = async {
                let owned = current_procedures().expect("inside a procedure scope");
                owned
                    .procedures()
                    .runner()
                    .stream(&alice, "orders.feed", json!({}))
                    .await
            };
            shop.run(&alice, work).await.unwrap()
        };
        shop.create(&globex, order("G-1", "Other tenant", 1)).await;
        shop.create(&bob, order("B-1", "Bob order", 20)).await;
        let pushed = tokio::time::timeout(EVENT_LIMIT, feed.next())
            .await
            .expect("a push within EVENT_LIMIT");
        assert_eq!(
            pushed.unwrap().unwrap()["tenant"],
            "acme",
            "the other tenant's change is not delivered"
        );

        // Panel 外壳只认浏览器 cookie 会话；这里把同一个 Board 组件直接挂在 runtime 上，procedure 按一个真实签发的 token 会话核对身份。
        let accounts = shop.ctx.fly_two_factor().unwrap();
        let login = accounts.login("alice", SecretString::from(super::PASSWORD), Some("acme"));
        let Ok(LoginStep::Authenticated(principal)) = login.await else {
            panic!("alice signs in with the password alone");
        };
        let issued = accounts
            .auth_sessions()
            .issue_token(principal, LoginOptions::default())
            .await
            .unwrap();
        let signed_in = alice.clone().with_auth_session(issued.session.id);
        shop.runtime.page(BOARD, Board::new).unwrap();
        let mut board = shop.runtime.test(BOARD, signed_in).await.unwrap();
        board.assert_see("B-1");
        shop.create(&bob, order("B-2", "Bob again", 30)).await;
        let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
        while !board.html().contains("B-2") {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the board never fetched B-2: {}",
                board.html()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            board.wait_loaded(EVENT_LIMIT).await;
        }
        shop.shutdown().await;
    });
}

/// 发货台没在读时订阅缓冲丢了变化：已入队的先交付，随后 `orders.feed` 以 `topic_lagged`（503，`Unavailable`）结束；
/// 重新订阅的流收到之后的变化。
#[test]
fn a_board_that_falls_behind_gets_topic_lagged_and_subscribes_again() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let baseline = dropped(&shop).await;
        let mut slow = open_feed(&shop, &alice).await;
        let mut announced = 0;
        while dropped(&shop).await == baseline {
            assert!(
                announced < MOST_ANNOUNCEMENTS,
                "{announced} announcements never overflowed the subscription"
            );
            announce(&shop.ctx, "acme").await;
            announced += 1;
        }

        let mut delivered = 0;
        let lagged = loop {
            let next = tokio::time::timeout(EVENT_LIMIT, slow.next()).await;
            match next.expect("the feed reports the lag in time") {
                Some(Ok(change)) => {
                    assert_eq!(change["tenant"], "acme");
                    delivered += 1;
                }
                Some(Err(error)) => break error,
                None => panic!("the feed ended without reporting topic_lagged"),
            }
        };
        assert!(delivered > 0, "the queued changes are delivered first");
        assert_eq!(lagged.kind(), LiveErrorKind::Unavailable);
        assert!(lagged.detail().contains("topic_lagged"), "{lagged:?}");
        let ended = tokio::time::timeout(EVENT_LIMIT, slow.next()).await;
        assert!(ended.expect("the feed closes").is_none());

        let mut again = open_feed(&shop, &alice).await;
        announce(&shop.ctx, "acme").await;
        let pushed = tokio::time::timeout(EVENT_LIMIT, again.next()).await;
        let change = pushed.expect("a push after subscribing again");
        assert_eq!(change.unwrap().unwrap()["tenant"], "acme");
        shop.shutdown().await;
    });
}
