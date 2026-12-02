//! 登录、TOTP、订单增改与租户隔离：N=1 与 N=3 走同一套断言，账户按轮转落在不同进程上；判据只来自 HTTP 状态、跳转位置、Livecell 回执与列表页文本。

use super::browser::Browser;
use super::livecell::{self, failed, has_remount};
use super::totp::dave_code;
use anyhow::{bail, ensure, Context, Result};

pub struct Accounts {
    pub alice: Browser,
    pub bob: Browser,
    pub carol: Browser,
    /// 本轮在 acme 创建的全部 reference，列表总数必须与它的长度一致。
    pub acme: Vec<String>,
}

pub fn order_fields<'a>(reference: &'a str, title: &'a str) -> [(&'a str, &'a str); 3] {
    [
        ("reference", reference),
        ("title", title),
        ("amount", "250"),
    ]
}

pub fn list(browser: &mut Browser, tenant: &str) -> Result<String> {
    let path = format!("/t/{tenant}/orders");
    crate::protocol::retry(
        &format!("list {path}"),
        std::time::Duration::from_secs(20),
        || {
            let (status, html) = browser.get_text(&path)?;
            ensure!(
                status == 200,
                "GET {path} on {} returned {status}",
                browser.port
            );
            Ok(html)
        },
    )
}

pub fn occurrences(html: &str, reference: &str) -> usize {
    html.matches(&format!(">{reference}<")).count()
}

pub fn tenant_total(html: &str) -> Result<u64> {
    let marker = "Orders in tenant</span>";
    let digits: String = html
        .split_once(marker)
        .context("list page has no tenant total")?
        .1
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Ok(digits.parse()?)
}

/// 行链接指向详情或编辑页，取包含该 reference 的那一行里的第一个订单 id。
pub fn order_id(html: &str, tenant: &str, reference: &str) -> Result<u64> {
    let row = html
        .split("<tr")
        .find(|row| row.contains(&format!(">{reference}<")))
        .with_context(|| format!("list has no row for {reference}"))?;
    let prefix = format!("/t/{tenant}/orders/");
    let digits: String = row
        .split_once(&prefix)
        .with_context(|| format!("row for {reference} has no record link"))?
        .1
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Ok(digits.parse()?)
}

/// 在新建页上一次提交字段与保存；回执不能是命令错误或重挂信号。
pub fn create(browser: &mut Browser, tenant: &str, reference: &str, title: &str) -> Result<()> {
    let path = format!("/t/{tenant}/orders/create");
    let (page, _) = livecell::mount(browser, &path)?;
    let event_id = format!("create-{reference}");
    let body = page.event(
        &event_id,
        &order_fields(reference, title),
        Some("$resource.save"),
    );
    let response = browser.livecell(&body)?;
    ensure!(
        response.status == 200,
        "save {reference} returned {}",
        response.status
    );
    let reply = livecell::reply(&response.body, &event_id)?;
    ensure!(
        !failed(&reply) && !has_remount(&reply),
        "save {reference} failed: {reply}"
    );
    Ok(())
}

pub fn run(ports: &[u16], password: &str, label: &str) -> Result<Accounts> {
    let node = |index: usize| ports[index % ports.len()];
    let mut alice = Browser::new(node(0));
    alice.sign_in("alice", password, None, "acme")?;
    let mut bob = Browser::new(node(1));
    bob.sign_in("bob", password, None, "acme")?;
    let mut carol = Browser::new(node(2));
    carol.sign_in("carol", password, None, "globex")?;
    println!("{label} login alice/bob/carol via real forms with CSRF on ports {ports:?}");

    let code = dave_code();
    Browser::new(node(1)).sign_in("dave", password, Some(&code), "acme")?;
    let mut replay = Browser::new(node(2));
    let login = replay.login("dave", password)?;
    super::browser::expect_redirect(&login, "/account/challenge", "dave second login")?;
    let replayed = replay.challenge(&code)?;
    ensure!(
        replayed.status == 401,
        "replayed TOTP code returned {}",
        replayed.status
    );
    println!("{label} totp dave accepted once, replay on another node rejected with 401");

    let mut accounts = Accounts {
        alice,
        bob,
        carol,
        acme: Vec::new(),
    };
    create(&mut accounts.alice, "acme", "C3-ALICE", "Alice order")?;
    create(&mut accounts.bob, "acme", "C3-BOB", "Bob order")?;
    create(&mut accounts.carol, "globex", "C3-CAROL", "Carol order")?;
    accounts
        .acme
        .extend(["C3-ALICE".to_owned(), "C3-BOB".to_owned()]);
    let html = list(&mut accounts.alice, "acme")?;
    let alices = order_id(&html, "acme", "C3-ALICE")?;
    println!("{label} crud orders created through Livecell events, alice order id={alices}");

    refuse_foreign_edit(&mut accounts.bob, alices)?;
    let view = accounts
        .alice
        .get_text(&format!("/t/acme/orders/{alices}"))?
        .1;
    ensure!(
        view.contains("Alice order") && !view.contains("Taken over"),
        "bob changed alice's order: {view}"
    );
    println!("{label} row-rule bob edit of alice order refused, row unchanged");

    isolate(&mut accounts.carol, alices)?;
    println!("{label} isolation carol sees no acme rows by list, direct URL or tenant switch");
    check_totals(&mut accounts, label)?;
    Ok(accounts)
}

fn refuse_foreign_edit(bob: &mut Browser, id: u64) -> Result<()> {
    let path = format!("/t/acme/orders/{id}/edit");
    let (status, html) = bob.get_text(&path)?;
    ensure!(
        status == 403 && html.contains("Access denied"),
        "bob's edit page of alice's order returned {status}: {html}"
    );
    let page = livecell::parse_page(&path, &html)?;
    let fields = order_fields("C3-ALICE", "Taken over");
    let response = bob.livecell(&page.event("bob-takeover", &fields, Some("$resource.save")))?;
    ensure!(
        response.status == 200,
        "bob's save returned {}",
        response.status
    );
    Ok(())
}

fn isolate(carol: &mut Browser, acme_id: u64) -> Result<()> {
    let html = list(carol, "globex")?;
    ensure!(
        occurrences(&html, "C3-CAROL") == 1,
        "carol's list lost her order"
    );
    ensure!(
        !html.contains("C3-ALICE") && !html.contains("C3-BOB"),
        "carol's list shows acme rows"
    );
    let (status, body) = carol.get_text("/t/acme/orders")?;
    ensure!(
        matches!(status, 403 | 404) && !body.contains("C3-ALICE"),
        "carol opened the acme list with {status}"
    );
    for path in [
        format!("/t/globex/orders/{acme_id}"),
        format!("/t/globex/orders/{acme_id}/edit"),
    ] {
        let (status, body) = carol.get_text(&path)?;
        ensure!(
            status == 404 && body.contains("Record not found"),
            "{path} returned {status}: {body}"
        );
        ensure!(!body.contains("Alice order"), "{path} leaked the acme row");
    }
    let switched = carol.select_tenant("acme")?;
    ensure!(
        switched.status == 404,
        "carol switching to acme returned {}",
        switched.status
    );
    Ok(())
}

pub fn check_totals(accounts: &mut Accounts, label: &str) -> Result<()> {
    let acme = tenant_total(&list(&mut accounts.alice, "acme")?)?;
    let globex = tenant_total(&list(&mut accounts.carol, "globex")?)?;
    ensure!(
        acme == accounts.acme.len() as u64,
        "acme total {acme}, created {}",
        accounts.acme.len()
    );
    ensure!(globex == 1, "globex total {globex}, created 1");
    println!("{label} totals acme={acme} globex={globex}");
    Ok(())
}

/// 最后一步：会把 bob 锁在窗口内，之后本轮不能再用 bob 登录。
pub fn rate_limit(port: u16, password: &str, label: &str) -> Result<()> {
    let mut browser = Browser::new(port);
    for attempt in 1..=5 {
        let response = browser.login("bob", "wrong-password-for-c3")?;
        ensure!(
            response.status == 401,
            "wrong password attempt {attempt} returned {}",
            response.status
        );
    }
    let limited = browser.login("bob", "wrong-password-for-c3")?;
    let correct = browser.login("bob", password)?;
    if limited.status != 429 || correct.status != 429 {
        bail!(
            "after 5 failures got {} and correct password got {}",
            limited.status,
            correct.status
        );
    }
    println!("{label} rate-limit 5 wrong passwords then 429, correct password also 429");
    Ok(())
}
