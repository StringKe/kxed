use kxed_runtime::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use sea_orm::{ConnectOptions, DatabaseConnection, DbBackend};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;

/// 回池探测的期限等于 `connect_timeout`，名额应在它之后很快放出。
const PROBE_LIMIT: Duration = Duration::from_secs(1);
/// 低于 nextest 的单用例 60s 上限；本地已有镜像时库容器约 10s 就绪。
const STARTUP: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    MySql,
    Tidb,
}

impl Engine {
    pub fn of_round() -> Self {
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
            .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL, MySQL or TiDB round");
        match url.split(':').next() {
            Some("postgres" | "postgresql") => Self::Postgres,
            Some("mysql") if shared_image().contains("pingcap/tidb") => Self::Tidb,
            Some("mysql") => Self::MySql,
            other => panic!("blackhole release needs PostgreSQL, MySQL or TiDB, got {other:?}"),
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

    fn url(self, address: &str) -> String {
        match self {
            Self::Postgres => format!("postgres://kxed:kxed@{address}:5432/kxed"),
            Self::MySql => format!("mysql://root:kxed@{address}:3306/kxed"),
            Self::Tidb => format!("mysql://root@{address}:4000/test"),
        }
    }

    pub fn sink(self) -> (&'static str, &'static str) {
        match self {
            Self::Postgres => (
                "CREATE TABLE IF NOT EXISTS sink (v BYTEA)",
                "INSERT INTO sink (v) VALUES ($1)",
            ),
            Self::MySql | Self::Tidb => (
                "CREATE TABLE IF NOT EXISTS sink (v LONGBLOB)",
                "INSERT INTO sink (v) VALUES (?)",
            ),
        }
    }

    pub fn backend(self) -> DbBackend {
        match self {
            Self::Postgres => DbBackend::Postgres,
            Self::MySql | Self::Tidb => DbBackend::MySql,
        }
    }

    pub fn pool_size(self, database: &DatabaseConnection) -> u32 {
        match self {
            Self::Postgres => database.get_postgres_connection_pool().size(),
            Self::MySql | Self::Tidb => database.get_mysql_connection_pool().size(),
        }
    }
}

/// 本用例自己的数据库容器，与轮次共享的库隔离；镜像取自轮次容器，客户端直连容器地址，不经端口转发的缓冲。
pub struct Server {
    name: String,
    engine: Engine,
    address: String,
    filter: Mutex<Filter>,
}

/// 与库容器共享网络命名空间的常驻 iptables 进程，按 stdin 的一行动作改规则。
/// 每次 `docker run` 新容器在负载下要约 1s，四个用例并发时更久，会吃掉空闲用例里黑洞必须先于回收落地的窗口。
struct Filter {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Filter {
    fn start(server: &str, port: u16) -> Self {
        let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
            .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
        let network = format!("container:{server}");
        let script = r#"echo ready; while read -r action; do iptables "$action" INPUT ! -i lo -p tcp --dport "$1" -j DROP && echo done || echo failed; done"#;
        let mut child = Command::new("docker")
            .args([
                "run",
                "--rm",
                "-i",
                "--pull",
                "never",
                "--cap-add",
                "NET_ADMIN",
            ])
            .args(["--network", network.as_str(), image.as_str()])
            .args(["sh", "-c", script, "sh", &port.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut filter = Self {
            child,
            stdin,
            stdout,
        };
        assert_eq!(
            filter.reply(),
            "ready",
            "the netfilter sidecar never started"
        );
        filter
    }

    fn apply(&mut self, action: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{action}").unwrap();
        stdin.flush().unwrap();
        assert_eq!(self.reply(), "done", "iptables {action} failed");
    }

    fn reply(&mut self) -> String {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        line.trim().to_owned()
    }
}

impl Drop for Filter {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Server {
    pub fn start(engine: Engine) -> Self {
        let image = shared_image();
        let name = format!("kxed-blackhole-{}", uuid::Uuid::new_v4().simple());
        let mut run = vec!["run", "--detach", "--rm", "--name", name.as_str()];
        run.extend(engine.environment().iter().copied());
        run.push(image.as_str());
        docker(&run);
        let address = docker(&[
            "inspect",
            "--format",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
            &name,
        ]);
        let filter = Mutex::new(Filter::start(&name, engine.port()));
        Self {
            name,
            engine,
            address,
            filter,
        }
    }

    pub async fn pool(&self, tune: impl Fn(&mut ConnectOptions) + Clone) -> DatabaseConnection {
        let config = SqlTaskStoreConfig::default()
            .with_url(self.engine.url(&self.address))
            .with_max_connections(1)
            .with_connect_timeout(PROBE_LIMIT)
            .with_startup_timeout(Duration::from_secs(5));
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

    pub fn netfilter(&self, action: &str) {
        self.filter.lock().unwrap().apply(action);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", &self.name])
            .output();
    }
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
