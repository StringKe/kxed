//! fly-tenant 跨 revision 混跑：三个容器共用同一 volume 里的 SQLite 业务库，逐台换成 HEAD 时基线签发的 cookie 仍有效、订单只落一行。
//! 再把一台换成 `LC_VERSION` 加一的 image：同版本之间照常转发，跨版本的首屏转发以 503 拒绝，跨版本的通知 relay 帧双向拒收并计数；其余两台随后整批替换，原 page 拿到重挂信号，带表单快照重挂后保存只落一行。判据全文见 docs/maintainers/RELIABILITY.md 的「新旧版本混跑」。

pub mod image;
mod relay;

use super::cluster::{Cluster, DATA, Env, NODES};
use crate::fly_cluster::browser::Browser;
use crate::fly_cluster::livecell::{self, Page};
use crate::fly_cluster::recovery::{REMOUNT_WINDOW, await_gone, remount, save_twice_over_http};
use crate::fly_cluster::tenant::{create, list, occurrences, order_fields};
use crate::protocol::http;
use crate::support;
use anyhow::{Result, bail, ensure};
use image::Variant;
use std::time::Duration;

const CREATE: &str = "/t/acme/orders/create";
const SETTLE: Duration = Duration::from_secs(60);

pub fn build(revision: &str) -> Result<()> {
    image::build(revision, Variant::Plain)?;
    image::build(revision, Variant::NextLc)
}

pub fn built(revision: &str) -> bool {
    [Variant::Plain, Variant::NextLc]
        .into_iter()
        .all(|variant| super::image::labelled_as(&image::tag(revision, variant), revision))
}

/// `base` 与 `head` 是完整提交哈希；HEAD 另需 `NextLc` image。
pub fn scenario(base: &str, head: &str) -> Result<()> {
    let password = support::random_hex(18)?;
    let secrets: Env = vec![
        ("KXED__FLY_TENANT__SEED_PASSWORD", password.clone()),
        ("KXED__FLY__ACCOUNTS__TOTP_KEY", support::random_hex(32)?),
        ("KXED__FABRIC__PSK", support::random_hex(32)?),
        (
            "KXED__SESSION__COOKIE__PROTECTION__KEY",
            crate::rooms_cluster::session_key()?,
        ),
    ];
    let mut cluster = Cluster::create(secrets, app_env())?;
    let images = Images {
        base: image::tag(base, Variant::Plain),
        head: image::tag(head, Variant::Plain),
        next_lc: image::tag(head, Variant::NextLc),
    };
    let result = drive(&mut cluster, &images, &password);
    if result.is_err() {
        cluster.print_logs();
    }
    cluster.remove();
    result
}

struct Images {
    base: String,
    head: String,
    next_lc: String,
}

fn app_env() -> Env {
    vec![
        (
            "KXED__DATABASE__URL",
            format!("sqlite://{DATA}/fly-tenant.sqlite?mode=rwc"),
        ),
        // 三个进程共用一个 SQLite 文件；image 按 production 运行，不读 local overlay 里的 WAL 设置。
        ("KXED__DATABASE__SQLITE_JOURNAL_MODE", "wal".to_owned()),
        ("KXED__FABRIC__ALLOW_PROCESS_LOCAL", "rate_limit".to_owned()),
        ("KXED__SECURITY__TRUSTED_PROXY__POLICY", "peer".to_owned()),
        // 场景经明文 HTTP 访问，Secure cookie 不会回传。
        ("KXED__SESSION__COOKIE__SECURE", "false".to_owned()),
        ("KXED__LIVECELL__FORWARD__GONE_GRACE", "500ms".to_owned()),
    ]
}

fn drive(cluster: &mut Cluster, images: &Images, password: &str) -> Result<()> {
    for args in [&["migrate", "up"][..], &["db", "seed", "--force"][..]] {
        cluster.once(&images.base, args)?;
    }
    for index in 0..NODES {
        cluster.launch(index, &images.base)?;
    }
    converged(cluster)?;
    let mut alice = Browser::new(cluster.nodes[0].http);
    alice.sign_in("alice", password, None, "acme")?;
    forwarding(cluster, &mut alice, |statuses| statuses == [200; NODES])?;
    let mut created = vec!["MIX-BASE".to_owned()];
    alice.port = cluster.nodes[0].http;
    create(&mut alice, "acme", "MIX-BASE", "Before the upgrade")?;
    for index in 0..NODES {
        cluster.stop(index)?;
        cluster.launch(index, &images.head)?;
        converged(cluster)?;
        forwarding(cluster, &mut alice, |statuses| statuses == [200; NODES])?;
        alice.port = cluster.nodes[index].http;
        let reference = format!("MIX-HEAD-{index}");
        create(&mut alice, "acme", &reference, "Mixed cluster")?;
        created.push(reference);
        each_once(&mut alice, &created)?;
        Browser::new(cluster.nodes[index].http).sign_in("bob", password, None, "acme")?;
        println!(
            "upgrade-mix fly rolling node={index}: cookie kept, bob signed in, {} orders once each",
            created.len()
        );
    }

    alice.port = cluster.nodes[0].http;
    let (held, _) = livecell::mount(&mut alice, CREATE)?;
    cluster.stop(2)?;
    cluster.launch(2, &images.next_lc)?;
    converged(cluster)?;
    let statuses = forwarding(cluster, &mut alice, |statuses| {
        split_by_version(statuses).is_ok()
    })?;
    println!(
        "upgrade-mix fly next-lc node=2: first screens {statuses:?}, cross-version forwards refused with 503"
    );
    relay::both_directions(cluster, password)?;

    for index in 0..2 {
        cluster.stop(index)?;
    }
    for index in 0..2 {
        cluster.launch(index, &images.next_lc)?;
    }
    converged(cluster)?;
    forwarding(cluster, &mut alice, |statuses| statuses == [200; NODES])?;
    remount_after_batch(&mut alice, &held, &mut created)?;
    each_once(&mut alice, &created)?;
    println!(
        "upgrade-mix fly batch next-lc: old page remounted, cookie kept, {} orders once each",
        created.len()
    );
    let logs = cluster.logs()?;
    super::probes::no_faults(&logs, true)?;
    println!("PASS: upgrade-mix fly");
    Ok(())
}

/// 同一个 alice cookie 在三台上各取一次首屏；首屏由 session 所在的进程渲染，跨版本时转发被拒。
/// 就绪与成员收敛早于节点间会话建立，这段时间的转发是带 Retry-After 的 503，按浏览器的做法在期限内重取，直到结论满足 `settled`；期限到了仍不满足说明转发结论本身不对。
fn forwarding(
    cluster: &Cluster,
    alice: &mut Browser,
    settled: impl Fn([u16; NODES]) -> bool,
) -> Result<[u16; NODES]> {
    crate::protocol::retry("Livecell first screens", SETTLE, || {
        let mut statuses = [0; NODES];
        for (index, status) in statuses.iter_mut().enumerate() {
            alice.port = cluster.nodes[index].http;
            *status = alice.get(CREATE)?.status;
        }
        ensure!(settled(statuses), "first screens answered {statuses:?}");
        Ok(statuses)
    })
}

/// 节点 0、1 是 HEAD，节点 2 是 `LC_VERSION` 加一：同版本的两台结论相同，另一版本相反，一边 200、一边 503。
fn split_by_version(statuses: [u16; NODES]) -> Result<()> {
    let [first, second, next] = statuses;
    let split = first == second && matches!((first, next), (200, 503) | (503, 200));
    if !split {
        bail!("first screens across a Livecell version split answered {statuses:?}");
    }
    Ok(())
}

fn remount_after_batch(alice: &mut Browser, held: &Page, created: &mut Vec<String>) -> Result<()> {
    let reference = "MIX-REMOUNT";
    let fields = order_fields(reference, "Remounted after the batch");
    await_gone(alice, held, None)?;
    let next = remount(alice, held, &fields, reference, REMOUNT_WINDOW)?;
    save_twice_over_http(alice, &next, &fields, reference)?;
    created.push(reference.to_owned());
    Ok(())
}

fn each_once(alice: &mut Browser, created: &[String]) -> Result<()> {
    let html = list(alice, "acme")?;
    for reference in created {
        let seen = occurrences(&html, reference);
        ensure!(
            seen == 1,
            "{reference} appears {seen} times on node {}",
            alice.port
        );
    }
    Ok(())
}

/// 每台都在 9090 上就绪，且看到 `NODES` 个存活成员。
fn converged(cluster: &Cluster) -> Result<()> {
    crate::protocol::retry("fly-tenant readiness", SETTLE, || {
        for node in cluster.serving() {
            let port = node.management;
            let ready = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/readyz", None)?;
            ensure!(ready.status == 200, "node {} is not ready", node.index);
            let metrics =
                http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
            let text = String::from_utf8(metrics.body)?;
            let live = super::probes::metric_sum(&text, "kxed_fabric_live_nodes");
            ensure!(
                live == NODES as f64,
                "node {} sees {live} live nodes",
                node.index
            );
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::split_by_version;

    #[test]
    fn only_a_clean_split_between_the_two_versions_passes() {
        split_by_version([200, 200, 503]).unwrap();
        split_by_version([503, 503, 200]).unwrap();
        for statuses in [
            [200, 200, 200],
            [200, 503, 503],
            [503, 503, 503],
            [200, 200, 500],
        ] {
            assert!(split_by_version(statuses).is_err(), "{statuses:?}");
        }
    }
}
