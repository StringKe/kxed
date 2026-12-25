//! 订单规则的用例经应用的真实 `build_app`：账户、Policy、`orders.*` procedure 与 Fly 的槽位都是启动出来的那一套，身份按页面回调的方式交给 procedure 流水线（`Shop::run` 进入与页面回调相同的 procedure 作用域）。

use super::Orders;
use super::form::{MAX_AMOUNT, MAX_REFERENCE_CHARS, MAX_TITLE_CHARS};
use super::procedures::NewOrder;
use crate::build_app;
use crate::db::accounts::membership;
use crate::seed::demo_accounts;
use crate::tests::{loader, runtime};
use garde::Validate;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::{Language, RecordPage, TableQuery, Viewer};
use kxed::plugins::livecell::{AppCtxLivecell, FlyAccounts, LivecellRuntime};
use kxed::plugins::seaorm::AppCtxDatabase;
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use kxed::prelude::{App, AppCtx, ConfigLoader};
use kxed::serde_json::{Value, json};
use kxed::testing::TestApp;
use std::future::Future;
use std::sync::Arc;

mod board;
mod board_flow;
mod links;
mod revoked;
mod sign_in;
mod signup;
mod summary;
mod transfer;
mod trash;

const PASSWORD: &str = "orders-test-password";
/// 账户 plugin 的 guard 取 `auth.default_guard`，用例显式给出同一个名字。
const GUARD: &str = "user";

/// 演示种子里的账户：acme 的 admin alice、成员 bob 与 dave，globex 的 admin carol，运维租户的 operator olivia。
struct Shop {
    app: TestApp,
    ctx: AppCtx,
    orders: Orders,
    runtime: Arc<LivecellRuntime>,
    _directory: tempfile::TempDir,
}

impl Shop {
    async fn start() -> Self {
        Self::start_with(|app| app).await
    }

    /// 在应用的真实装配之后再改一步，例如追加测试路由或覆盖状态。
    async fn start_with(change: impl FnOnce(App) -> App) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let loader: ConfigLoader = loader(directory.path());
        let app = TestApp::start(change(build_app(loader).unwrap()))
            .await
            .unwrap();
        let ctx = app.app().clone();
        let accounts = ctx.fly_accounts().unwrap();
        demo_accounts(accounts.admin().unwrap(), PASSWORD)
            .await
            .unwrap();
        let orders = Orders::new(ctx.db().unwrap().as_ref().clone(), accounts).unwrap();
        let runtime = ctx.require_state::<LivecellRuntime>().unwrap();
        Self {
            app,
            ctx,
            orders,
            runtime,
            _directory: directory,
        }
    }

    fn accounts(&self) -> Arc<FlyAccounts> {
        self.ctx.fly_accounts().unwrap()
    }

    async fn id(&self, username: &str) -> String {
        let admin = self.accounts();
        let found = admin.admin().unwrap().find_user_id(username).await;
        found.unwrap().unwrap().to_string()
    }

    /// 与 Livecell 页面回调一样：procedure 槽位按 `viewer` 的身份调用。
    async fn run<F: Future>(&self, viewer: &Viewer, work: F) -> F::Output {
        self.runtime.within_procedures(viewer, work).await
    }

    async fn create(&self, viewer: &Viewer, data: Value) -> i64 {
        let created = self.run(viewer, self.orders.create(viewer, &data)).await;
        created.unwrap()
    }

    /// `list_deleted` 在调用时就取回本页的 procedure 句柄，所以整个调用放进作用域里。
    async fn trashed(&self, viewer: &Viewer) -> RecordPage {
        let load = async { self.orders.list_deleted(viewer, &TableQuery::new()).await };
        self.run(viewer, load).await.expect("trash page")
    }

    async fn total(&self, viewer: &Viewer) -> u64 {
        let page = self
            .run(viewer, self.orders.list(viewer, &TableQuery::new()))
            .await
            .expect("orders page");
        assert!(
            page.records()
                .iter()
                .all(|record| record.value()["id"].is_i64())
        );
        page.total().expect("orders total")
    }

    async fn shutdown(self) {
        self.app.shutdown().await.unwrap();
    }
}

fn order(reference: &str, title: &str, amount: i64) -> Value {
    json!({"reference": reference, "title": title, "amount": amount})
}

#[test]
fn members_change_only_their_own_rows_and_admins_change_every_row_in_their_tenant() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let dave = shop.viewer("dave", "acme").await;
        let alices = shop.create(&alice, order("A-1", "Alice order", 10)).await;
        let bobs = shop.create(&bob, order("B-1", "Bob order", 20)).await;

        let refused = shop
            .run(
                &bob,
                orders.update(&bob, &alices, &order("A-1", "Taken over", 99)),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        let deleted = shop.run(&bob, orders.delete(&bob, &alices)).await;
        assert_eq!(deleted.unwrap_err().kind(), ResourceErrorKind::Denied);
        let kept = shop
            .run(&alice, orders.find(&alice, &alices))
            .await
            .unwrap();
        assert_eq!(
            (kept["title"].as_str(), kept["amount"].as_i64()),
            (Some("Alice order"), Some(10))
        );

        let bob_on_alices = shop.run(&bob, orders.access(&bob, Some(&alices))).await;
        let bob_on_alices = bob_on_alices.unwrap();
        assert!(bob_on_alices.allows(ResourceOperation::View));
        assert!(!bob_on_alices.allows(ResourceOperation::Update));
        let bob_on_bobs = shop.run(&bob, orders.access(&bob, Some(&bobs))).await;
        assert!(bob_on_bobs.unwrap().allows(ResourceOperation::Update));
        let dave_on_bobs = shop.run(&dave, orders.access(&dave, Some(&bobs))).await;
        assert!(!dave_on_bobs.unwrap().allows(ResourceOperation::Delete));

        let edit = |title| order("B-1", title, 21);
        shop.run(&bob, orders.update(&bob, &bobs, &edit("Bob edited")))
            .await
            .unwrap();
        let adminned = order("B-1", "Admin edited", 22);
        shop.run(&alice, orders.update(&alice, &bobs, &adminned))
            .await
            .unwrap();
        let found = shop.run(&bob, orders.find(&bob, &bobs)).await.unwrap();
        assert_eq!(found["title"], "Admin edited");
        shop.run(&alice, orders.delete(&alice, &bobs))
            .await
            .unwrap();
        assert_eq!(shop.total(&alice).await, 1);
        shop.shutdown().await;
    });
}

#[test]
fn rows_of_another_tenant_do_not_exist_for_any_operation() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let carol = shop.viewer("carol", "globex").await;
        let acme = shop.create(&alice, order("A-1", "Acme order", 10)).await;
        shop.create(&carol, order("G-1", "Globex order", 30)).await;

        let not_found = |error: kxed::plugins::livecell::fly::ResourceError| error.kind();
        let found = shop.run(&carol, orders.find(&carol, &acme)).await;
        assert_eq!(not_found(found.unwrap_err()), ResourceErrorKind::NotFound);
        let access = shop.run(&carol, orders.access(&carol, Some(&acme))).await;
        assert_eq!(not_found(access.unwrap_err()), ResourceErrorKind::NotFound);
        let hijack = order("A-1", "Hijacked", 1);
        let updated = shop
            .run(&carol, orders.update(&carol, &acme, &hijack))
            .await;
        assert_eq!(not_found(updated.unwrap_err()), ResourceErrorKind::NotFound);
        let deleted = shop.run(&carol, orders.delete(&carol, &acme)).await;
        assert_eq!(not_found(deleted.unwrap_err()), ResourceErrorKind::NotFound);
        assert_eq!(shop.total(&carol).await, 1);
        assert_eq!(shop.total(&alice).await, 1);
        let kept = shop.run(&alice, orders.find(&alice, &acme)).await.unwrap();
        assert_eq!(kept["title"], "Acme order");
        shop.shutdown().await;
    });
}

#[test]
fn a_tenant_the_viewer_does_not_belong_to_grants_nothing() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        // 非成员签不出会话，没有会话的 viewer 连权限都查不到。
        let forged = shop.viewer("carol", "acme").await;
        assert!(forged.auth_session().is_none());
        let access = shop.run(&forged, orders.access(&forged, None)).await;
        assert_eq!(access.unwrap_err().kind(), ResourceErrorKind::Denied);
        let created = shop
            .run(&forged, orders.create(&forged, &order("X-1", "Forged", 1)))
            .await;
        assert_eq!(created.unwrap_err().kind(), ResourceErrorKind::Denied);
        let refused = shop
            .run(&forged, orders.list(&forged, &TableQuery::new()))
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        // 另一套用户体系里 subject 恰好是 alice 的 id，也不是 acme 的管理员。
        let stranger = shop.viewer("alice", "acme").await.with_guard("shop");
        let access = shop.run(&stranger, orders.access(&stranger, None)).await;
        assert_eq!(access.unwrap_err().kind(), ResourceErrorKind::Denied);
        // 运维租户的 operator 不属于任何业务租户的订单。
        let operator = shop.viewer("olivia", "ops").await;
        let access = shop.run(&operator, orders.access(&operator, None)).await;
        assert!(!access.unwrap().allows(ResourceOperation::List));
        let alice = shop.viewer("alice", "acme").await;
        assert_eq!(shop.total(&alice).await, 0);
        shop.shutdown().await;
    });
}

#[test]
fn resubmitting_the_same_reference_returns_the_existing_order() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let first = shop.create(&bob, order("R-7", "Retry me", 5)).await;
        assert_eq!(shop.create(&bob, order("R-7", "Retry me", 5)).await, first);
        let different = order("R-7", "Different", 5);
        let taken = shop.run(&bob, orders.create(&bob, &different)).await;
        assert_eq!(taken.unwrap_err().kind(), ResourceErrorKind::Conflict);
        let same = order("R-7", "Retry me", 5);
        let other = shop.run(&alice, orders.create(&alice, &same)).await;
        assert_eq!(other.unwrap_err().kind(), ResourceErrorKind::Conflict);
        let too_much = order("R-8", "Too much", 1_000_001);
        let too_much = shop.run(&bob, orders.create(&bob, &too_much)).await;
        let too_much = too_much.unwrap_err();
        assert_eq!(too_much.kind(), ResourceErrorKind::Invalid);
        assert_eq!(too_much.field(), Some("amount"));
        assert_eq!(shop.total(&alice).await, 1);
        shop.shutdown().await;
    });
}

/// 输入框下的说明与 procedure input 的 garde 规则写的是同一组上限；服务端校验一次退回全部不合格的字段。
#[test]
fn form_hints_state_the_enforced_limits_and_the_input_returns_every_failing_field() {
    use crate::i18n::MESSAGES;
    let zh = Language::parse("zh-CN").unwrap();
    let limits = [
        ("order-reference-hint", MAX_REFERENCE_CHARS.to_string()),
        ("order-title-hint", MAX_TITLE_CHARS.to_string()),
        ("order-amount-hint", MAX_AMOUNT.to_string()),
    ];
    for language in [Language::default(), zh.clone()] {
        for (key, limit) in &limits {
            let message = MESSAGES.text(&language, key);
            assert!(message.contains(limit.as_str()), "{key}: {message}");
        }
    }
    let fields = |input: NewOrder| -> Vec<String> {
        let report = input.validate().unwrap_err();
        report.iter().map(|(path, _)| path.to_string()).collect()
    };
    let input = |reference: &str, title: String, amount| NewOrder {
        reference: reference.to_owned(),
        title,
        amount,
    };
    let long_title = "t".repeat(MAX_TITLE_CHARS + 1);
    assert_eq!(fields(input("A 1", long_title, 1)), ["reference", "title"]);
    assert_eq!(fields(input("A-1", "   ".to_owned(), 1)), ["title"]);
    assert_eq!(
        fields(input("A-1", "t".to_owned(), MAX_AMOUNT + 1)),
        ["amount"]
    );
    assert!(input("A-1", "t".to_owned(), 7).validate().is_ok());
    assert_eq!(Orders::localized_plural_label(&zh), "订单");
}

/// 金额带货币前缀、千分位与两位小数；列表里的金额列右对齐，运营上下核对时能按位比较。
/// 详情是两列的条目栅格，右对齐会把条目推到格子另一侧，所以与其他条目同样左对齐。
#[test]
fn amounts_render_with_currency_and_two_decimals_and_the_column_aligns_right() {
    use kxed::plugins::livecell::sdui::{MemoryRecords, TableState};
    let record =
        json!({"id": 1, "reference": "A-1", "title": "t", "amount": 1234567, "owner": "ada"});
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(vec![record.clone()])));
    runtime().block_on(state.load());
    let table = Orders::table(&state).render_to_string();
    let cell =
        "class=\"kxed-table-cell kxed-table-number\" data-align=\"end\" style=\"text-align:end\"";
    assert!(table.contains(cell), "{table}");
    assert!(table.contains("¥1,234,567.00"), "{table}");
    let detail = Orders::infolist(&record).render_to_string();
    assert!(!detail.contains("text-align:end"), "{detail}");
    assert!(detail.contains("¥1,234,567.00"), "{detail}");
}

/// 成员角色被撤销之后，`row_rule` 子查询不再把这个人当 admin：写语句自己拒绝，与先前的权限检查无关。
async fn revoke_admin(shop: &Shop, user: &str) {
    let id: i64 = shop.id(user).await.parse().unwrap();
    membership::Entity::update_many()
        .col_expr(membership::Column::Role, Expr::value("member"))
        .filter(membership::Column::UserId.eq(id))
        .exec(shop.ctx.db().unwrap().as_ref())
        .await
        .unwrap();
}
