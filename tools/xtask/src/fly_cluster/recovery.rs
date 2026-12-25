//! 进程故障下的页面恢复：SIGKILL 之后 session 仍有效、重挂带回表单快照且重放幂等，SIGSTOP 期间在存活节点重提同一订单，恢复后同一 reference 只落一行。

use super::browser::Browser;
use super::livecell::{self, Page, Socket, failed, has_remount};
use super::spawn::Cluster;
use super::tenant::{Accounts, create, list, occurrences, order_fields};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::time::{Duration, Instant};

pub(super) const SAVE: &str = "$resource.save";
/// owner 进程已退出时重挂只等本机判定 owner 离线与 `gone_grace`。
pub(crate) const REMOUNT_WINDOW: Duration = Duration::from_secs(20);

/// owner 死后的第一条事件：WebSocket 或 HTTP 上拿到 remount 信号，或 N=1 重启后直接 404。
pub(crate) fn await_gone(
    browser: &mut Browser,
    page: &Page,
    mut socket: Option<&mut Socket>,
) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut attempt = 0;
    let mut last = String::from("no reply");
    while Instant::now() < deadline {
        attempt += 1;
        let event_id = format!("gone-{attempt}");
        let body = page.event(&event_id, &[("title", "probe")], None);
        if let Some(open) = socket.as_deref_mut() {
            match open.send(&body, &event_id) {
                Ok(reply) if has_remount(&reply) => return Ok("websocket-remount".to_owned()),
                Ok(reply) => last = format!("websocket {reply}"),
                Err(error) => {
                    last = format!("websocket error {error:#}");
                    socket = None;
                }
            }
        } else {
            match browser.livecell(&body) {
                Ok(response) => {
                    let signalled = livecell::reply(&response.body, &event_id)
                        .is_ok_and(|reply| has_remount(&reply));
                    if response.status == 200 && signalled {
                        return Ok("http-remount".to_owned());
                    }
                    if matches!(response.status, 404 | 410) {
                        return Ok(format!("http-{}", response.status));
                    }
                    last = format!(
                        "http {} {}",
                        response.status,
                        String::from_utf8_lossy(&response.body)
                    );
                }
                Err(error) => last = format!("http error {error:#}"),
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "no remount signal for page {} within 20s, last: {last}",
        page.token
    )
}

/// 带表单快照重挂两次：拿回新 page、快照原值回到页面，同一 `(page, event_id)` 不铸第二个 page。
pub(crate) fn remount(
    browser: &mut Browser,
    page: &Page,
    fields: &[(&str, &str)],
    restored: &str,
    window: Duration,
) -> Result<Page> {
    let body = page.remount("c3-remount", fields);
    let first = crate::protocol::retry("remount", window, || {
        let response = browser.livecell(&body)?;
        ensure!(
            response.status == 200,
            "remount returned {}",
            response.status
        );
        let reply = livecell::reply(&response.body, "c3-remount")?;
        ensure!(
            !failed(&reply) && !has_remount(&reply),
            "remount failed: {reply}"
        );
        ensure!(
            reply.to_string().contains(restored),
            "remount did not restore {restored}"
        );
        Ok(reply)
    })?;
    let next = page.successor(&first)?;
    ensure!(
        next.token != page.token,
        "remount reused the dead page token"
    );
    let again = browser.livecell(&body)?;
    let replayed = livecell::reply(&again.body, "c3-remount")?;
    ensure!(
        replayed["page"].as_str() == Some(next.token.as_str()),
        "replayed remount minted another page: {replayed}"
    );
    Ok(next)
}

pub(super) fn saved(reply: &Value, what: &str) -> Result<()> {
    ensure!(
        !failed(reply) && !has_remount(reply),
        "{what} failed: {reply}"
    );
    Ok(())
}

pub fn restart_single(cluster: &mut Cluster, accounts: &mut Accounts, label: &str) -> Result<()> {
    let reference = "C3-RESTART";
    let fields = order_fields(reference, "Survives restart");
    let (page, _) = livecell::mount(&mut accounts.alice, "/t/acme/orders/create")?;
    cluster.kill(0)?;
    cluster.relaunch(0)?;
    super::wait_ready(cluster, 1)?;
    let before = list(&mut accounts.alice, "acme")?;
    ensure!(
        occurrences(&before, "C3-ALICE") == 1,
        "session or orders lost across restart"
    );
    let signal = await_gone(&mut accounts.alice, &page, None)?;
    let next = remount(
        &mut accounts.alice,
        &page,
        &fields,
        reference,
        REMOUNT_WINDOW,
    )?;
    ensure!(
        next.token.len() == 32,
        "N=1 page token must be 32 hex, got {}",
        next.token
    );
    save_twice_over_http(&mut accounts.alice, &next, &fields, reference)?;
    accounts.acme.push(reference.to_owned());
    println!(
        "{label} PASS sigkill restart session=kept signal={signal} remount=restored replay=idempotent"
    );
    Ok(())
}

pub(crate) fn save_twice_over_http(
    browser: &mut Browser,
    page: &Page,
    fields: &[(&str, &str)],
    reference: &str,
) -> Result<()> {
    let body = page.event("c3-save", fields, Some(SAVE));
    let first = browser.livecell(&body)?;
    saved(
        &livecell::reply(&first.body, "c3-save")?,
        "save after remount",
    )?;
    let again = browser.livecell(&body)?;
    ensure!(
        again.status == 200,
        "replayed save returned {}",
        again.status
    );
    let html = list(browser, "acme")?;
    ensure!(
        occurrences(&html, reference) == 1,
        "{reference} was written {} times",
        occurrences(&html, reference)
    );
    Ok(())
}

/// 同一浏览器 session 在另一节点 GET 首屏，由 owner 渲染，page tag 仍是 owner 的。
pub fn forwarded_mount(ports: &[u16], accounts: &mut Accounts, label: &str) -> Result<Page> {
    let path = "/t/acme/orders/create";
    let (owned, _) = livecell::mount(&mut accounts.alice, path)?;
    let (local, _) = livecell::mount(&mut accounts.bob, path)?;
    ensure!(
        owned.tag() != local.tag(),
        "alice and bob pages share a node tag"
    );
    accounts.alice.port = ports[1];
    let (forwarded, _) = livecell::mount(&mut accounts.alice, path)?;
    ensure!(
        forwarded.tag() == owned.tag(),
        "GET on node 1 was not rendered by the session owner"
    );
    println!(
        "{label} forwarded-mount GET via node 1 rendered by owner tag={}",
        owned.tag()
    );
    accounts.alice.port = ports[2];
    Ok(forwarded)
}

/// bob 的 page 所在进程被 SIGSTOP：经存活节点提交超时或失败，改用新登录在存活节点重提，恢复后只有一行。
pub fn freeze(
    cluster: &mut Cluster,
    accounts: &mut Accounts,
    password: &str,
    label: &str,
) -> Result<()> {
    let reference = "C3-FROZEN";
    let fields = order_fields(reference, "Frozen owner");
    let (page, _) = livecell::mount(&mut accounts.bob, "/t/acme/orders/create")?;
    cluster.freeze(1)?;
    let started = Instant::now();
    accounts.bob.port = cluster.nodes[2].http;
    let stuck = page.event("c3-frozen", &fields, Some(SAVE));
    let outcome = match accounts.bob.livecell(&stuck) {
        Ok(response) => format!("status={}", response.status),
        Err(error) => format!("client-error={}", error.root_cause()),
    };
    let mut fresh = Browser::new(cluster.nodes[2].http);
    fresh.sign_in("bob", password, None, "acme")?;
    create(&mut fresh, "acme", reference, "Frozen owner")?;
    cluster.signal(1, "-CONT")?;
    super::wait_ready(cluster, 3)?;
    accounts.bob.port = cluster.nodes[1].http;
    let _ = accounts.bob.livecell(&stuck);
    let html = list(&mut accounts.bob, "acme")?;
    ensure!(
        occurrences(&html, reference) == 1,
        "{reference} was written {} times",
        occurrences(&html, reference)
    );
    accounts.acme.push(reference.to_owned());
    println!(
        "{label} sigstop node=1 stuck-save {outcome} resubmitted on node 2, sigcont after {}ms, {reference} rows=1",
        started.elapsed().as_millis()
    );
    Ok(())
}

/// alice 的 WebSocket 连在节点 2、page 归节点 0；handler 按收件人发出的会话通知由 owner 经代理推到这条连接，之后 SIGKILL 节点 0，在节点 2 重挂并经新 WebSocket 保存。
pub fn kill_owner(
    cluster: &mut Cluster,
    accounts: &mut Accounts,
    page: &Page,
    label: &str,
) -> Result<()> {
    let reference = "C3-KILLED";
    let fields = order_fields(reference, "Owner killed");
    let (mut socket, _) = Socket::open(&accounts.alice, page)?;
    let typed = socket.send(&page.event("c3-typing", &fields, None), "c3-typing")?;
    saved(&typed, "proxied field update")?;
    println!(
        "{label} websocket node 2 proxied page owned by tag={}",
        page.tag()
    );
    let notice = accounts.alice.request(
        "POST",
        "/api/notice",
        "application/json",
        br#"{"message": "C3 pushed by owner"}"#,
    )?;
    ensure!(
        notice.status == 204,
        "POST /api/notice returned {}",
        notice.status
    );
    socket
        .await_push("livecell-notifications")
        .context("the owner's session notification never reached the proxied WebSocket")?;
    println!("{label} owner push reached the WebSocket proxied by node 2");
    cluster.kill(0)?;
    let signal = await_gone(&mut accounts.alice, page, Some(&mut socket))?;
    let next = remount(
        &mut accounts.alice,
        page,
        &fields,
        reference,
        REMOUNT_WINDOW,
    )?;
    ensure!(
        next.tag() != page.tag(),
        "remounted page still carries the dead owner tag"
    );
    let html = list(&mut accounts.alice, "acme")?;
    ensure!(
        occurrences(&html, "C3-ALICE") == 1,
        "session did not survive the owner kill"
    );
    let (mut socket, _) =
        Socket::open(&accounts.alice, &next).context("WebSocket to the remounted page")?;
    let body = next.event("c3-save", &fields, Some(SAVE));
    saved(
        &socket.send(&body, "c3-save")?,
        "save over WebSocket after remount",
    )?;
    let replay = accounts.alice.livecell(&body)?.status;
    let html = list(&mut accounts.alice, "acme")?;
    ensure!(
        occurrences(&html, reference) == 1,
        "{reference} was written {} times",
        occurrences(&html, reference)
    );
    accounts.acme.push(reference.to_owned());
    println!(
        "{label} PASS sigkill node=0 signal={signal} remount tag={} session=kept replay_status={replay} {reference} rows=1",
        next.tag()
    );
    Ok(())
}
