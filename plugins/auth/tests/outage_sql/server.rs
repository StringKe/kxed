use kxed_core::testing::EVENT_LIMIT;
use kxed_plugin_auth::sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 故障期间每次取连接与建连都在这个期限内失败，认证调用才由 `operation_timeout` 封顶而不是挂到外层守护上限。
pub const CONNECT_LIMIT: Duration = Duration::from_secs(1);
const STARTUP_RETRY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    MySql,
}

impl Engine {
    /// 引擎跟随轮次的认证测试库；TiDB 轮次没有可冻结或加黑洞的库容器。
    pub fn of_round() -> Self {
        let url = std::env::var("KXED_AUTH_TEST_DATABASE_URL")
            .expect("KXED_AUTH_TEST_DATABASE_URL must name the PostgreSQL or MySQL round");
        match url.split(':').next() {
            Some("postgres" | "postgresql") => Self::Postgres,
            Some("mysql") => Self::MySql,
            other => panic!("auth SQL outage needs PostgreSQL or MySQL, got {other:?}"),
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
}

/// 本用例自己的库容器，pause 与黑洞都不碰轮次共享的库；镜像取自轮次容器，客户端直连容器地址，不经端口转发的缓冲。
pub struct Server {
    name: String,
    engine: Engine,
    address: String,
    paused: bool,
}

impl Server {
    pub fn start(engine: Engine) -> Self {
        let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
            .expect("KXED_TEST_TASK_DATABASE_CONTAINER must name the round's database container");
        let image = docker(&["inspect", "--format", "{{.Config.Image}}", &shared]);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the host clock is after the Unix epoch")
            .as_nanos();
        let name = format!("kxed-auth-outage-{}-{stamp}", std::process::id());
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
            paused: false,
        }
    }

    /// 库容器刚启动时拒绝连接，在 `EVENT_LIMIT` 内重试到第一次建连成功。
    pub async fn connect(&self) -> DatabaseConnection {
        let mut options = ConnectOptions::new(self.engine.url(&self.address));
        options
            .max_connections(4)
            .min_connections(0)
            .connect_timeout(CONNECT_LIMIT)
            .acquire_timeout(CONNECT_LIMIT)
            .sqlx_logging(false);
        tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                match Database::connect(options.clone()).await {
                    Ok(database) => return database,
                    Err(_) => tokio::time::sleep(STARTUP_RETRY).await,
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{} never accepted connections", self.name))
    }

    /// `docker pause`：连接仍在，内核照常确认，报文无人处理，等同库进程被 SIGSTOP。
    pub fn pause(&mut self) {
        docker(&["pause", &self.name]);
        self.paused = true;
    }

    pub fn unpause(&mut self) {
        docker(&["unpause", &self.name]);
        self.paused = false;
    }

    /// 库容器网络命名空间里 DROP 服务端口的入站包：不确认、不复位，等同单向网络分区。
    pub fn blackhole(&self) {
        self.netfilter("-I");
    }

    pub fn unblackhole(&self) {
        self.netfilter("-D");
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
        if self.paused {
            let _ = Command::new("docker")
                .args(["unpause", &self.name])
                .output();
        }
        let _ = Command::new("docker")
            .args(["rm", "--force", &self.name])
            .output();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker")
        .args(args)
        .output()
        .expect("docker must be on PATH");
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("docker prints UTF-8")
        .trim()
        .to_owned()
}
