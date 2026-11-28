mod redis;
mod sql;

pub struct Fixture {
    pub namespace: String,
    backend: Backend,
}

enum Backend {
    Sql(sql::Fixture),
    Redis(redis::Fixture),
}

impl Fixture {
    pub async fn new(url: &str) -> Result<Self, String> {
        if matches!(backend(url), "redis" | "valkey") {
            let fixture = redis::Fixture::new(url).await?;
            Ok(Self {
                namespace: fixture.namespace.clone(),
                backend: Backend::Redis(fixture),
            })
        } else {
            let fixture = sql::Fixture::new(url).await?;
            Ok(Self {
                namespace: fixture.namespace.clone(),
                backend: Backend::Sql(fixture),
            })
        }
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        match &self.backend {
            Backend::Sql(fixture) => fixture.cleanup().await,
            Backend::Redis(fixture) => fixture.cleanup().await,
        }
    }
}

pub fn backend(url: &str) -> &'static str {
    match url.split_once(":").map(|(scheme, _)| scheme) {
        Some("redis" | "rediss") => "redis",
        Some("valkey" | "valkeys") => "valkey",
        Some("mysql") => "mysql",
        Some("postgres" | "postgresql") => "postgres",
        _ => "unsupported",
    }
}
