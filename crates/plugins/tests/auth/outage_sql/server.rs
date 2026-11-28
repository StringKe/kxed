use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::auth::sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// 故障期间每次取连接与建连都在这个期限内失败，认证调用才由 `operation_timeout` 封顶而不是挂到外层守护上限。
pub const CONNECT_LIMIT: Duration = Duration::from_secs(1);
const STARTUP_RETRY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    MySql,
    Tidb,
}

impl Engine {
    /// 引擎跟随轮次的认证测试库。
    pub fn of_round() -> Self {
        let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL")
            .expect("KXED_TEST_AUTH_DATABASE_URL must name the PostgreSQL, MySQL or TiDB round");
        match url.split(':').next() {
            Some("postgres" | "postgresql") => Self::Postgres,
            Some("mysql") if shared_image().contains("pingcap/tidb") => Self::Tidb,
            Some("mysql") => Self::MySql,
            other => panic!("auth SQL outage needs PostgreSQL, MySQL or TiDB, got {other:?}"),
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
}

/// 本用例自己的库容器，pause 与黑洞都不碰轮次共享的库；镜像取自轮次容器，客户端直连容器地址，不经端口转发的缓冲。
pub struct Server {
    name: String,
    engine: Engine,
    pub address: String,
    paused: bool,
    /// 第二个 docker 网络与容器在其上的地址：经它连接的客户端可以单独被黑洞。
    second: Option<(String, String)>,
}

impl Server {
    pub fn start(engine: Engine) -> Self {
        let image = shared_image();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the host clock is after the Unix epoch")
            .as_nanos();
        // 同一进程里的用例并发启动时时刻可能相同，序号让容器名不冲突。
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("kxed-auth-outage-{}-{stamp}-{sequence}", std::process::id());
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
        Self {
            name,
            engine,
            address,
            paused: false,
            second: None,
        }
    }

    /// 把容器再接到一个本用例专用的网络上，返回它在那里的地址；两个地址之间只有目的地址不同。
    pub fn second_address(&mut self) -> String {
        let network = format!("{}-net", self.name);
        docker(&["network", "create", &network]);
        docker(&["network", "connect", &network, &self.name]);
        let format = format!("{{{{(index .NetworkSettings.Networks \"{network}\").IPAddress}}}}");
        let address = docker(&["inspect", "--format", &format, &self.name]);
        self.second = Some((network, address.clone()));
        address
    }

    pub fn url(&self) -> String {
        self.engine.url(&self.address)
    }

    pub async fn connect(&self) -> DatabaseConnection {
        self.connect_to(&self.address).await
    }

    /// 库容器刚启动时拒绝连接，在 `EVENT_LIMIT` 内重试到第一次建连成功。
    pub async fn connect_to(&self, address: &str) -> DatabaseConnection {
        let mut options = ConnectOptions::new(self.engine.url(address));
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
        self.netfilter("-I", None);
    }

    pub fn unblackhole(&self) {
        self.netfilter("-D", None);
    }

    /// 只丢发往 `address` 的报文：经这个地址连接的实例与库分区，经另一个地址连接的实例照常读写。
    pub fn cut(&self, address: &str) {
        self.netfilter("-I", Some(address));
    }

    pub fn heal(&self, address: &str) {
        self.netfilter("-D", Some(address));
    }

    fn netfilter(&self, action: &str, destination: Option<&str>) {
        let image = std::env::var("KXED_TEST_NETFILTER_IMAGE")
            .expect("KXED_TEST_NETFILTER_IMAGE must name an image with iptables");
        let port = self.engine.port().to_string();
        let network = format!("container:{}", self.name);
        let mut run = vec!["run", "--rm", "--pull", "never", "--cap-add", "NET_ADMIN"];
        run.extend(["--network", network.as_str(), image.as_str()]);
        run.extend(["iptables", action, "INPUT", "!", "-i", "lo", "-p", "tcp"]);
        if let Some(destination) = destination {
            run.extend(["-d", destination]);
        }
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
        if let Some((network, _)) = &self.second {
            let _ = Command::new("docker")
                .args(["network", "rm", network])
                .output();
        }
    }
}

fn shared_image() -> String {
    let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
        .expect("KXED_TEST_TASK_DATABASE_CONTAINER must name the round's database container");
    docker(&["inspect", "--format", "{{.Config.Image}}", &shared])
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
