use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// faketime 镜像首次初始化数据目录要跑完整的 initdb，远长于事件等待上限。
const CONTAINER_BOOT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
pub enum Engine {
    Postgres,
    Mysql,
    Tidb,
}

impl Engine {
    fn image(self) -> String {
        let (variable, service) = match self {
            Self::Postgres => ("KXED_TEST_PG_FAKETIME_IMAGE", "postgres-faketime"),
            Self::Mysql => ("KXED_TEST_MYSQL_FAKETIME_IMAGE", "mysql-faketime"),
            Self::Tidb => ("KXED_TEST_TIDB_FAKETIME_IMAGE", "tidb-faketime"),
        };
        std::env::var(variable).unwrap_or_else(|_| {
            panic!("{variable} must name the image built by `docker compose --profile tools build {service}`")
        })
    }

    fn port(self) -> &'static str {
        match self {
            Self::Postgres => "5432/tcp",
            Self::Mysql => "3306/tcp",
            Self::Tidb => "4000/tcp",
        }
    }

    fn environment(self) -> &'static [&'static str] {
        match self {
            Self::Postgres => &["-e", "POSTGRES_PASSWORD=kxed", "-e", "POSTGRES_DB=kxed"],
            Self::Mysql => &[
                "-e",
                "MYSQL_ROOT_PASSWORD=kxed",
                "-e",
                "MYSQL_DATABASE=kxed",
            ],
            Self::Tidb => &[],
        }
    }

    fn url(self, address: &str) -> String {
        match self {
            Self::Postgres => format!("postgres://postgres:kxed@{address}/kxed"),
            Self::Mysql => format!("mysql://root:kxed@{address}/kxed"),
            Self::Tidb => format!("mysql://root@{address}/test"),
        }
    }
}

/// 专用数据库容器经 libfaketime 读偏移文件，运行中改偏移就是服务器墙钟跳变；monotonic 时钟不受影响，与 NTP 步进一致。
pub struct FakeClockDatabase {
    name: String,
    pub url: String,
    offset: AtomicI64,
}

impl FakeClockDatabase {
    pub async fn start(engine: Engine) -> Self {
        let image = engine.image();
        let name = format!("kxed-task-sql-faketime-{}", uuid::Uuid::new_v4().simple());
        let published = format!("127.0.0.1::{}", engine.port().trim_end_matches("/tcp"));
        let mut args = vec!["run", "-d", "--pull", "never", "--name", &name];
        args.extend(["-p", &published]);
        args.extend(engine.environment().iter().copied());
        args.push(&image);
        docker(&args);
        let mut server = Self {
            url: String::new(),
            name,
            offset: AtomicI64::new(0),
        };
        let port = docker(&["port", &server.name, engine.port()]);
        let address = port.lines().next().expect("published port").trim();
        server.url = engine.url(address);
        server.wait_ready().await;
        server
    }

    /// 初始化阶段的临时服务器不监听 TCP，能经发布端口连上并执行查询才算就绪。
    async fn wait_ready(&self) {
        let ready = async {
            loop {
                let connected = sea_orm::Database::connect(self.url.as_str()).await;
                if let Ok(database) = connected {
                    if database.ping().await.is_ok() {
                        let _ = database.close().await;
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        tokio::time::timeout(CONTAINER_BOOT, ready)
            .await
            .unwrap_or_else(|_| panic!("{} never accepted connections", self.name));
    }

    /// 偏移是相对真实墙钟的绝对值，返回相对上一次偏移的跳变秒数；只接受带符号的纯秒数，写成 `+400s` 时 libfaketime 报 invalid time offset。
    /// 先写临时文件再 rename：libfaketime 每次取时间都重读偏移文件，读到截断后的空文件会让 mysqld 整个 exit。
    pub fn jump_to(&self, offset_secs: i64) -> i64 {
        let line = format!(
            "echo {offset_secs:+} > /var/lib/faketime/offset.next && mv /var/lib/faketime/offset.next /var/lib/faketime/offset"
        );
        docker(&["exec", &self.name, "sh", "-c", &line]);
        offset_secs - self.offset.swap(offset_secs, Ordering::AcqRel)
    }
}

impl Drop for FakeClockDatabase {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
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
    String::from_utf8(output.stdout).unwrap()
}
