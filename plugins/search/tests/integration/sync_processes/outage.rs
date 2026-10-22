//! 业务库整体中断：relay 子进程与父进程共用一个专用数据库容器，依次 `docker stop` 后 `docker start`、`docker pause` 后
//! `docker unpause`。容器取轮次库容器的镜像，固定发布到本机一个端口，重启后地址不变；轮次共享的库容器不受影响。

use super::{
    assert_index_matches, drained, setup, teardown, wall_seconds, Churn, Endpoints, Relays, LEASE,
};
use crate::support::{until, until_async};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Database};
use std::process::Command;
use std::time::{Duration, Instant};

const FAILURES: &str = "kxed_search_sync_relay_round_failure_total";
const LAST_SUCCESS: &str = "kxed_search_sync_relay_last_success_timestamp_seconds";
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
enum Fault {
    Stop,
    Pause,
}

struct Server {
    name: String,
    url: String,
}

impl Server {
    fn start() -> Self {
        let base = std::env::var("KXED_TEST_SEARCH_DATABASE_URL")
            .expect("set KXED_TEST_SEARCH_DATABASE_URL");
        let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
            .expect("KXED_TEST_TASK_DATABASE_CONTAINER must name the round's database container");
        let image = docker(&["inspect", "--format", "{{.Config.Image}}", &shared]);
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let postgres = base.starts_with("postgres:") || base.starts_with("postgresql:");
        // TiDB 镜像不读 MySQL 的初始化变量，root 没有口令，自带 `test` 库；缺省存储是进程内 unistore。
        let (inner, environment, url): (u16, &[&str], String) = if postgres {
            (
                5432,
                &["POSTGRES_USER=kxed", "POSTGRES_PASSWORD=kxed"],
                format!("postgres://kxed:kxed@127.0.0.1:{port}/kxed"),
            )
        } else if image.contains("tidb") {
            (4000, &[], format!("mysql://root@127.0.0.1:{port}/test"))
        } else {
            (
                3306,
                &["MYSQL_ROOT_PASSWORD=kxed", "MYSQL_DATABASE=kxed"],
                format!("mysql://root:kxed@127.0.0.1:{port}/kxed"),
            )
        };
        let server = Self {
            name: format!("kxed-search-outage-{}", std::process::id()),
            url,
        };
        server.remove();
        let publish = format!("127.0.0.1:{port}:{inner}");
        let mut run = vec!["run", "--detach", "--name", server.name.as_str()];
        run.extend(["--publish", publish.as_str()]);
        for variable in environment {
            run.extend(["--env", *variable]);
        }
        run.push(image.as_str());
        docker(&run);
        server
    }

    async fn ready(&self) {
        until_async("the outage database to accept statements", async || {
            if let Ok(database) = Database::connect(self.url.as_str()).await {
                let ready = database.execute_unprepared("SELECT 1").await.is_ok();
                let _ = database.close().await;
                if ready {
                    return true;
                }
            }
            tokio::time::sleep(POLL).await;
            false
        })
        .await;
    }

    fn inject(&self, fault: Fault) {
        let verb = match fault {
            Fault::Stop => "stop",
            Fault::Pause => "pause",
        };
        docker(&[verb, &self.name]);
    }

    fn restore(&self, fault: Fault) {
        let verb = match fault {
            Fault::Stop => "start",
            Fault::Pause => "unpause",
        };
        docker(&[verb, &self.name]);
    }

    /// 同名容器可能是上次中途退出的运行留下的，开始前与结束时都按名字删除，连同匿名数据卷。
    fn remove(&self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.name])
            .output();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.remove();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// 每次中断都在积压未排空时注入，保持到超过三倍租约且每个 relay 都记下失败轮次；恢复后每个 relay 不重启即再次
/// 成功完成轮次，积压排空且没有 dead letter，索引与业务表逐行一致。父进程在中断期间不访问数据库：
/// 冻结的库上没有客户端期限的语句会一直等下去。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL, KXED_TEST_SEARCH_ELASTICSEARCH_URL and KXED_TEST_TASK_DATABASE_CONTAINER"]
async fn relays_recover_from_a_stopped_and_a_paused_database() {
    let server = Server::start();
    server.ready().await;
    let ends = Endpoints {
        database: server.url.clone(),
        ..Endpoints::from_env("kxed_search_outage", "kxedo")
    };
    let (db, search) = setup(&ends).await;
    let relays = Relays::spawn(&[ends.clone(), ends.clone()]);
    let mut churn = Churn::new();
    churn.run_for(&db, &search, LEASE).await;
    drained(&search, "the initial backlog to drain").await;
    for fault in [Fault::Stop, Fault::Pause] {
        churn.run_for(&db, &search, LEASE).await;
        let before: Vec<f64> = (0..relays.count())
            .map(|index| relays.metric(index, FAILURES, ""))
            .collect();
        server.inject(fault);
        let held = Instant::now();
        let all_failed =
            || (0..relays.count()).all(|index| relays.metric(index, FAILURES, "") > before[index]);
        while held.elapsed() < LEASE * 3 || !all_failed() {
            assert!(
                held.elapsed() < crate::support::EVENT_LIMIT,
                "{fault:?}: relays never counted a failed round"
            );
            tokio::time::sleep(POLL).await;
        }
        let restored = wall_seconds();
        server.restore(fault);
        server.ready().await;
        for index in 0..relays.count() {
            until(
                "every relay to finish a round after the database returns",
                || relays.metric(index, LAST_SUCCESS, "") > restored,
            )
            .await;
        }
        churn.run_for(&db, &search, LEASE).await;
        drained(&search, "the backlog to drain after the database returns").await;
        assert_index_matches(&db, &search).await;
    }
    drop(relays);
    teardown(&ends, &search).await;
}
