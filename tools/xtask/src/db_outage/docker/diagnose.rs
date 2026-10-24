use super::{Container, Kind};
use crate::db_outage::client::host_secs;
use crate::support;
use anyhow::Result;
use std::path::PathBuf;

impl Container {
    /// 结算失败时的现场，必须在容器删除前取：KV 容器给出服务器时钟、记录与过期索引分数，SQL 容器把这些 Task 的行落盘。
    pub fn diagnose(&self, ids: &[&str], scene: &str) -> String {
        match self.kind {
            Kind::Redis | Kind::Valkey => self.keys(ids),
            Kind::Postgres | Kind::Mysql | Kind::Tidb => match self.dump_rows(ids, scene) {
                Ok(path) => format!("{} Task rows saved to {}", self.name, path.display()),
                Err(error) => format!("{} Task rows unavailable: {error:#}", self.name),
            },
        }
    }

    fn keys(&self, ids: &[&str]) -> String {
        let cli = match self.kind {
            Kind::Valkey => "valkey-cli",
            _ => "redis-cli",
        };
        let run = |command: &[&str]| -> String {
            let mut args = vec![
                "exec",
                self.name.as_str(),
                cli,
                "-a",
                self.password.as_str(),
                "--no-auth-warning",
            ];
            args.extend_from_slice(command);
            match self.docker_quiet(&args) {
                Ok(output) => String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .replace('\n', " "),
                Err(error) => format!("{error:#}"),
            }
        };
        // 主机休眠后容器墙钟会前跳，保留期按服务器时间提前到期；并列两边时间才看得出来。
        let mut report = format!("{} TIME={} host={}", self.name, run(&["TIME"]), host_secs());
        for id in ids {
            let pattern = format!("*:task:{id}");
            let keys = run(&["--scan", "--pattern", pattern.as_str()]);
            report.push_str(&format!("\n  {id}: keys=[{keys}]"));
            for key in keys.split_whitespace() {
                let base = key.trim_end_matches(&format!(":task:{id}")).to_owned();
                let member = format!("task:{id}");
                let score = run(&["ZSCORE", &format!("{base}:expires"), member.as_str()]);
                report.push_str(&format!(
                    " m={} expires_score={score}",
                    run(&["HGET", key, "m"])
                ));
            }
        }
        report
    }

    /// 行与服务器时钟同一条语句读出，看得出结果读到 404 时记录是否在、是否已过期。TiDB 镜像不带客户端，借 MySQL 镜像共享其网络命名空间连接。
    fn dump_rows(&self, ids: &[&str], scene: &str) -> Result<PathBuf> {
        let list = ids
            .iter()
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(",");
        let (clock, length) = match self.kind {
            Kind::Postgres => (
                "CAST(FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000) AS BIGINT)",
                "octet_length(result)",
            ),
            _ => (
                "CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS SIGNED)",
                "LENGTH(result)",
            ),
        };
        let sql = format!(
            "SELECT namespace, id, incarnation, format_version, state, generation, owner, lease_until, expires, {length} AS result_bytes, {clock} AS clock FROM kxed_task_records WHERE id IN ({list}) ORDER BY id"
        );
        let password = format!("MYSQL_PWD={}", self.password);
        let network = format!("container:{}", self.name);
        let name = self.name.as_str();
        let client = Kind::Mysql.image();
        let args: Vec<&str> = match self.kind {
            Kind::Postgres => vec![
                "exec", name, "psql", "-U", "postgres", "-d", "kxed", "-c", &sql,
            ],
            Kind::Mysql => vec![
                "exec",
                "-e",
                &password,
                name,
                "mysql",
                "-h127.0.0.1",
                "-uroot",
                "kxed",
                "-e",
                &sql,
            ],
            // tidb 格子不起 MySQL 容器，本机通常没有这个客户端镜像，缺时按 Docker Hub 镜像源拉取。
            _ => vec![
                "run",
                "--rm",
                "--pull",
                "missing",
                "--network",
                &network,
                &client,
                "mysql",
                "-h127.0.0.1",
                "-P4000",
                "-uroot",
                "test",
                "-e",
                &sql,
            ],
        };
        let output = self.docker_quiet(&args)?;
        let slug: String = scene
            .chars()
            .map(|char| {
                if char.is_ascii_alphanumeric() {
                    char
                } else {
                    '-'
                }
            })
            .collect();
        let directory = support::target_directory(&support::workspace_root())?
            .join("db-outage")
            .join(slug);
        std::fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{name}.txt"));
        let rows = String::from_utf8_lossy(&output.stdout);
        std::fs::write(&path, format!("host_secs={}\n{sql}\n{rows}", host_secs()))?;
        Ok(path)
    }
}
