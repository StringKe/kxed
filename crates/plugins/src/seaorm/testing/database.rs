use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbErr};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{SystemTime, UNIX_EPOCH};

/// 设成非空值时 [`TestDatabase`] 被丢弃后不删库，留给失败用例排查；用完自己删。
const KEEP: &str = "KXED_TEST_SEAORM_KEEP_DATABASE";

#[derive(Clone, Copy)]
enum Server {
    Postgres,
    MySql,
}

/// 一个测试独占的库 `kxed_test_<32 位十六进制>`，建在 `admin_url` 所在的服务器上，丢弃时删除。
/// 不用事务回滚做隔离：那会改变 `.within` 与 Task 领取的语义。
/// ```no_run
/// # async fn demo() -> Result<(), kxed_plugins::seaorm::sea_orm::DbErr> {
/// use kxed_plugins::seaorm::testing::TestDatabase;
///
/// let admin_url = std::env::var("APP_TEST_DATABASE_URL").expect("set APP_TEST_DATABASE_URL");
/// let database = TestDatabase::create(&admin_url).await?;
/// // 把 database.url() 作为 `database.url` 交给被测应用，它启动时在这个空库上迁移。
/// assert!(database.url().contains(database.name()));
/// # Ok(())
/// # }
/// ```
pub struct TestDatabase {
    admin_url: String,
    name: String,
    url: String,
    server: Server,
    released: bool,
}

impl TestDatabase {
    /// `admin_url` 是能建库的 `postgres://`、`postgresql://` 或 `mysql://` 连接串，它自己指向的库不被改动。
    /// # Errors
    /// URL 不是这三种 scheme、连不上或没有建库权限时返回错误。
    pub async fn create(admin_url: &str) -> Result<Self, DbErr> {
        let server = Server::of(admin_url)?;
        let name = unique_name();
        let url = with_database(admin_url, &name).ok_or_else(|| {
            DbErr::Custom("the admin database URL has no host to create a test database on".into())
        })?;
        execute(admin_url, &server.create_sql(&name)).await?;
        Ok(Self {
            admin_url: admin_url.to_owned(),
            name,
            url,
            server,
            released: false,
        })
    }

    /// 指向新库的连接串，其余部分（凭据、主机、查询参数）与 `admin_url` 相同。
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 立即删库并等它完成，不受 `KXED_TEST_SEAORM_KEEP_DATABASE` 影响。
    /// # Errors
    /// 连不上或删库失败时返回错误。
    pub async fn drop_database(mut self) -> Result<(), DbErr> {
        self.released = true;
        execute(&self.admin_url, &self.server.drop_sql(&self.name)).await
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        let keep = std::env::var_os(KEEP).is_some_and(|value| !value.is_empty());
        if self.released || keep {
            return;
        }
        let admin_url = std::mem::take(&mut self.admin_url);
        let sql = self.server.drop_sql(&self.name);
        // `Drop` 里不能 await，测试的 runtime 也可能正在退出：另起线程带自己的 runtime，等它删完再返回。
        let worker = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| DbErr::Custom(format!("test database runtime: {error}")))?;
            runtime.block_on(execute(&admin_url, &sql))
        });
        match worker.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                crate::seaorm::connection::cause::warn("test database was not dropped", &error)
            }
            Err(_) => tracing::warn!("the thread dropping a test database panicked"),
        }
    }
}

impl Server {
    fn of(url: &str) -> Result<Self, DbErr> {
        if url.starts_with("postgres://") || url.starts_with("postgresql://") {
            Ok(Self::Postgres)
        } else if url.starts_with("mysql://") {
            Ok(Self::MySql)
        } else {
            Err(DbErr::Custom(
                "TestDatabase needs a postgres://, postgresql:// or mysql:// URL; SQLite tests use sqlite::memory:".into(),
            ))
        }
    }

    /// 库名只含 `[0-9a-z_]`，不需要转义。
    fn create_sql(self, name: &str) -> String {
        match self {
            Self::Postgres => format!("CREATE DATABASE \"{name}\""),
            Self::MySql => format!("CREATE DATABASE `{name}`"),
        }
    }

    /// 被测应用的连接池可能还连着这个库：PostgreSQL 用 `FORCE` 断开它们，MySQL 删库不受连接影响。
    fn drop_sql(self, name: &str) -> String {
        match self {
            Self::Postgres => format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
            Self::MySql => format!("DROP DATABASE IF EXISTS `{name}`"),
        }
    }
}

async fn execute(admin_url: &str, sql: &str) -> Result<(), DbErr> {
    let mut options = ConnectOptions::new(admin_url.to_owned());
    options.max_connections(1).min_connections(0);
    let admin = Database::connect(options).await?;
    let executed = admin.execute_unprepared(sql).await.map(drop);
    let closed = admin.close().await;
    executed.and(closed)
}

/// 两个测试进程同时建库也不重名：`RandomState` 每个进程的种子不同，再混入进程号与当前时刻。
fn unique_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let word = |salt: u8| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u32(std::process::id());
        hasher.write_u128(nanos);
        hasher.finish()
    };
    format!("kxed_test_{:016x}{:016x}", word(0), word(1))
}

/// 把 URL 的路径换成 `name`，凭据、主机与查询参数原样保留。
fn with_database(url: &str, name: &str) -> Option<String> {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };
    let authority = base.find("://")? + 3;
    let host_end = base[authority..]
        .find('/')
        .map_or(base.len(), |slash| authority + slash);
    if host_end == authority {
        return None;
    }
    let query = query.map(|query| format!("?{query}")).unwrap_or_default();
    Some(format!("{}/{name}{query}", &base[..host_end]))
}

#[cfg(test)]
mod tests {
    use super::{unique_name, with_database, Server};

    #[test]
    fn the_database_name_replaces_only_the_path() {
        assert_eq!(
            with_database(
                "postgres://app:secret@db:5432/postgres?sslmode=require",
                "t"
            )
            .as_deref(),
            Some("postgres://app:secret@db:5432/t?sslmode=require")
        );
        assert_eq!(
            with_database("mysql://root@127.0.0.1:3306", "t").as_deref(),
            Some("mysql://root@127.0.0.1:3306/t")
        );
        assert_eq!(with_database("mysql:///app", "t"), None);
        assert_eq!(with_database("not a url", "t"), None);
    }

    #[test]
    fn names_are_distinct_and_fit_every_backend() {
        let (first, second) = (unique_name(), unique_name());
        assert_ne!(first, second);
        assert!(
            first.starts_with("kxed_test_") && first.len() <= 63,
            "{first}"
        );
    }

    /// SQLite 与写错的 scheme 在连库之前拒绝，错误不回显 URL。
    #[test]
    fn only_server_backends_are_accepted() {
        for url in ["sqlite::memory:", "http://secret@host/db"] {
            let error = Server::of(url).err().expect("refused").to_string();
            assert!(!error.contains("secret"), "{error}");
            assert!(error.contains("sqlite::memory:"), "{error}");
        }
    }
}
