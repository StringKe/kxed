//! 每个用例自己的数据库容器：镜像取自轮次的库容器，停机、冻结与黑洞都只落在它上面，不碰轮次共享库。
//! 宿主端口在 `docker run` 时固定，`docker stop` 再 `docker start` 后应用的连接串仍然有效。

use kxed::testing::EVENT_LIMIT;
use std::process::Command;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Engine {
    Postgres,
    MySql,
    Tidb,
}

impl Engine {
    pub(super) fn of_round() -> Self {
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
            .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL, MySQL or TiDB round");
        match url.split(':').next() {
            Some("postgres" | "postgresql") => Self::Postgres,
            Some("mysql") if shared_image().contains("pingcap/tidb") => Self::Tidb,
            Some("mysql") => Self::MySql,
            other => panic!("resident-sql outages need PostgreSQL, MySQL or TiDB, got {other:?}"),
        }
    }

    fn port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::MySql => 3306,
            Self::Tidb => 4000,
        }
    }

    fn environment(self) -> &'static [&'static str] {
        match self {
            Self::Postgres => &["-e", "POSTGRES_PASSWORD=kxed", "-e", "POSTGRES_USER=kxed"],
            Self::Tidb => &[],
            Self::MySql => &[
                "-e",
                "MYSQL_ROOT_PASSWORD=kxed",
                "-e",
                "MYSQL_DATABASE=kxed",
            ],
        }
    }
}

pub(super) struct Server {
    name: String,
    engine: Engine,
    host_port: u16,
}

impl Server {
    pub(super) fn start(engine: Engine) -> Self {
        let image = shared_image();
        let name = format!(
            "kxed-resident-sql-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        );
        let host_port = free_port();
        let publish = format!("127.0.0.1:{host_port}:{}", engine.port());
        // 不带 `--rm`：stop 之后还要 start 回来，删除由 Drop 负责。
        let mut run = vec!["run", "--detach", "--name", name.as_str()];
        run.extend(["--publish", publish.as_str()]);
        run.extend(engine.environment().iter().copied());
        run.push(image.as_str());
        docker(&run);
        Self {
            name,
            engine,
            host_port,
        }
    }

    pub(super) fn url(&self) -> String {
        let port = self.host_port;
        match self.engine {
            Engine::Postgres => format!("postgres://kxed:kxed@127.0.0.1:{port}/kxed"),
            Engine::MySql => format!("mysql://root:kxed@127.0.0.1:{port}/kxed"),
            Engine::Tidb => format!("mysql://root@127.0.0.1:{port}/test"),
        }
    }

    pub(super) fn stop(&self) {
        docker(&["stop", &self.name]);
    }

    pub(super) fn start_again(&self) {
        docker(&["start", &self.name]);
    }

    pub(super) fn pause(&self) {
        docker(&["pause", &self.name]);
    }

    pub(super) fn unpause(&self) {
        docker(&["unpause", &self.name]);
    }

    /// 在容器的网络命名空间里丢弃发往数据库端口的入站包：连接不报错，请求与建连都停在半路。
    pub(super) fn netfilter(&self, action: &str) {
        let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
            .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
        let port = self.engine.port().to_string();
        let network = format!("container:{}", self.name);
        let mut run = vec!["run", "--rm", "--pull", "never", "--cap-add", "NET_ADMIN"];
        run.extend(["--network", network.as_str(), image.as_str()]);
        run.extend(["iptables", action, "INPUT", "!", "-i", "lo", "-p", "tcp"]);
        run.extend(["--dport", port.as_str(), "-j", "DROP"]);
        docker(&run);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.name])
            .output();
    }
}

/// 宿主端口由内核临时分配后释放，再交给 docker 固定绑定。
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn shared_image() -> String {
    let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
        .expect("KXED_TEST_TASK_DATABASE_CONTAINER must name the round's database container");
    docker(&["inspect", "--format", "{{.Config.Image}}", &shared])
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

/// 库容器从启动到接受连接的等待；MySQL 官方镜像首启要先初始化数据目录。
pub(super) async fn wait_accepting(url: &str) {
    use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, Database};
    let started = Instant::now();
    loop {
        let error = match Database::connect(url).await {
            Ok(db) => match db.execute_unprepared("SELECT 1").await {
                Ok(_) => return,
                Err(error) => error,
            },
            Err(error) => error,
        };
        assert!(
            started.elapsed() < EVENT_LIMIT,
            "the database container never accepted connections: {error}"
        );
        kxed::tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
