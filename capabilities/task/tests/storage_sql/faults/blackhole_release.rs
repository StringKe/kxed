use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use sea_orm::{
    ConnectOptions, ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use std::process::Command;
use std::time::Duration;
use tokio::time::Instant;

/// 远大于内核发送缓冲：对端黑洞后写入停在发送缓冲里，连接带着未写出的数据回池。
const WRITE_BYTES: usize = 16 << 20;
const ABANDON_AFTER: Duration = Duration::from_millis(300);
/// 回池探测的期限等于 `connect_timeout`，名额应在它之后很快放出。
const PROBE_LIMIT: Duration = Duration::from_secs(1);
const RELEASED_WITHIN: Duration = Duration::from_secs(3);
/// 低于 nextest 的单用例 60s 上限；本地已有镜像时库容器约 10s 就绪。
const STARTUP: Duration = Duration::from_secs(45);

#[derive(Clone, Copy)]
enum Engine {
    Postgres,
    MySql,
}

impl Engine {
    fn of_round() -> Self {
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
            .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL or MySQL round");
        match url.split(':').next() {
            Some("postgres" | "postgresql") => Self::Postgres,
            Some("mysql") => Self::MySql,
            other => panic!("blackhole release needs PostgreSQL or MySQL, got {other:?}"),
        }
    }

    fn port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::MySql => 3306,
        }
    }

    fn environment(self) -> [&'static str; 4] {
        match self {
            Self::Postgres => ["-e", "POSTGRES_PASSWORD=kxed", "-e", "POSTGRES_USER=kxed"],
            Self::MySql => [
                "-e",
                "MYSQL_ROOT_PASSWORD=kxed",
                "-e",
                "MYSQL_DATABASE=kxed",
            ],
        }
    }

    fn url(self, address: &str) -> String {
        match self {
            Self::Postgres => format!("postgres://kxed:kxed@{address}:5432/kxed"),
            Self::MySql => format!("mysql://root:kxed@{address}:3306/kxed"),
        }
    }

    fn sink(self) -> (&'static str, &'static str) {
        match self {
            Self::Postgres => (
                "CREATE TABLE IF NOT EXISTS sink (v BYTEA)",
                "INSERT INTO sink (v) VALUES ($1)",
            ),
            Self::MySql => (
                "CREATE TABLE IF NOT EXISTS sink (v LONGBLOB)",
                "INSERT INTO sink (v) VALUES (?)",
            ),
        }
    }

    fn backend(self) -> DbBackend {
        match self {
            Self::Postgres => DbBackend::Postgres,
            Self::MySql => DbBackend::MySql,
        }
    }

    fn pool_size(self, database: &DatabaseConnection) -> u32 {
        match self {
            Self::Postgres => database.get_postgres_connection_pool().size(),
            Self::MySql => database.get_mysql_connection_pool().size(),
        }
    }
}

/// 本用例自己的数据库容器，与轮次共享的库隔离；镜像取自轮次容器，客户端直连容器地址，不经端口转发的缓冲。
struct Server {
    name: String,
    engine: Engine,
    address: String,
}

impl Server {
    fn start(engine: Engine) -> Self {
        let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
            .expect("KXED_TEST_TASK_DATABASE_CONTAINER must name the round's database container");
        let image = docker(&["inspect", "--format", "{{.Config.Image}}", &shared]);
        let name = format!("kxed-blackhole-{}", uuid::Uuid::new_v4().simple());
        let mut run = vec!["run", "--detach", "--rm", "--name", name.as_str()];
        run.extend(engine.environment());
        run.push(image.as_str());
        docker(&run);
        let address = docker(&[
            "inspect",
            "--format",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
            &name,
        ]);
        Self {
            name,
            engine,
            address,
        }
    }

    async fn pool(&self, tune: impl Fn(&mut ConnectOptions) + Clone) -> DatabaseConnection {
        let config = SqlTaskStoreConfig {
            url: self.engine.url(&self.address).into(),
            max_connections: 1,
            connect_timeout: PROBE_LIMIT,
            startup_timeout: Duration::from_secs(5),
            ..Default::default()
        };
        let started = Instant::now();
        loop {
            let tune = tune.clone();
            let opened = SqlTaskStore::__connect_pool(&config, |options| {
                options.min_connections(0);
                tune(options);
            });
            match opened.await {
                Ok(database) => return database,
                Err(error) => assert!(
                    started.elapsed() < STARTUP,
                    "{} never accepted connections: {error:?}",
                    self.name
                ),
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    fn netfilter(&self, action: &str) {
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
            .args(["rm", "--force", &self.name])
            .output();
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

/// 连接在黑洞前开好事务，黑洞后发出 16MiB 参数写入，`ABANDON_AFTER` 后放弃；`hold` 之后才交还连接。
/// 交还时名额必须在 `RELEASED_WITHIN` 内放出：回池清理只能直接丢弃连接，不能等写缓冲写出或对端回包。
async fn abandoned_write_releases_its_slot(
    tune: impl Fn(&mut ConnectOptions) + Clone,
    hold: Duration,
) {
    let engine = Engine::of_round();
    let server = Server::start(engine);
    let database = server.pool(tune).await;
    let (create, insert) = engine.sink();
    database.execute_unprepared(create).await.unwrap();
    let transaction = database.begin().await.unwrap();
    server.netfilter("-I");
    let payload =
        Statement::from_sql_and_values(engine.backend(), insert, [vec![7_u8; WRITE_BYTES].into()]);
    let write = tokio::time::timeout(ABANDON_AFTER, transaction.execute_raw(payload)).await;
    assert!(
        write.is_err(),
        "the write must still be blocked when abandoned"
    );
    tokio::time::sleep(hold).await;
    drop(transaction);
    let abandoned = Instant::now();
    while engine.pool_size(&database) > 0 {
        assert!(
            abandoned.elapsed() < RELEASED_WITHIN,
            "the blackholed connection still holds the only pool slot"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    server.netfilter("-D");
}

/// 回池探测超时后的硬关闭直接丢弃连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn an_abandoned_write_on_a_blackholed_connection_frees_the_pool_slot() {
    abandoned_write_releases_its_slot(|_| {}, Duration::ZERO).await;
}

/// 超过 `max_lifetime` 的连接在探测之前就被判定关闭，同样直接丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn an_overage_connection_with_an_abandoned_write_frees_the_pool_slot() {
    let lifetime = Duration::from_millis(100);
    abandoned_write_releases_its_slot(
        move |options| {
            options.max_lifetime(lifetime);
        },
        lifetime,
    )
    .await;
}
