use super::wire::{
    ColSpec, col_def, err_pkt, handshake_pkt, ok_pkt, read_pkt, send_resultset, write_pkt,
};
use crate::seaorm::DatabaseConfig;
use kxed_core::ConfigLoader;
use sea_orm::DatabaseConnection;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

#[derive(Default)]
pub(super) struct PresetMockState {
    pub(super) version: Mutex<String>,
    pub(super) reject_set_code: AtomicU16,
    pub(super) restrict_fair_locking: AtomicU16,
    pub(super) ignore_isolation_set: AtomicBool,
    pub(super) ignore_fair_locking_set: AtomicBool,
    pub(super) next_session_id: AtomicU32,
    pub(super) next_stmt_id: AtomicU32,
    pub(super) accepted_conns: AtomicUsize,
    pub(super) queries: Mutex<Vec<(u32, String)>>,
    pub(super) sever_notify: Notify,
}

pub(super) struct PresetMockServer {
    port: u16,
    pub(super) state: Arc<PresetMockState>,
    task: tokio::task::JoinHandle<()>,
}

impl PresetMockServer {
    pub(super) async fn start(version: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(PresetMockState {
            version: Mutex::new(version.to_owned()),
            next_session_id: AtomicU32::new(100),
            next_stmt_id: AtomicU32::new(1),
            ..PresetMockState::default()
        });
        let st = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conn_st = st.clone();
                conn_st.accepted_conns.fetch_add(1, Ordering::AcqRel);
                tokio::spawn(async move {
                    let _ = handle_conn(stream, conn_st).await;
                });
            }
        });
        Self { port, state, task }
    }

    pub(super) fn url(&self) -> String {
        format!(
            "mysql://root:@127.0.0.1:{}/test?ssl-mode=DISABLED",
            self.port
        )
    }

    pub(super) async fn connect_named(
        &self,
        name: &str,
        preset_enabled: bool,
        on_failure: Option<&str>,
    ) -> Result<DatabaseConnection, sea_orm::DbErr> {
        let url_key = format!("database.connections.{name}.url");
        let enabled_key = format!("database.connections.{name}.tidb_session_preset.enabled");
        let failure_key = format!("database.connections.{name}.tidb_session_preset.on_failure");
        let mut loader = ConfigLoader::testing()
            .with_override("database.url", self.url())
            .unwrap()
            .with_override("database.max_connections", 1)
            .unwrap()
            .with_override("database.min_connections", 1)
            .unwrap()
            .with_override("database.acquire_timeout", "400ms")
            .unwrap()
            .with_override("database.release_ping_timeout", "2s")
            .unwrap()
            .with_override(&url_key, self.url())
            .unwrap();
        if preset_enabled {
            loader = loader.with_override(&enabled_key, true).unwrap();
        }
        if let Some(policy) = on_failure {
            loader = loader.with_override(&failure_key, policy).unwrap();
        }
        loader
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap()
            .connection(name)
            .unwrap()
            .connect()
            .await
    }

    pub(super) fn sever_active_connections(&self) {
        self.state.sever_notify.notify_waiters();
    }

    pub(super) fn mark(&self) -> usize {
        self.state.queries.lock().unwrap().len()
    }

    pub(super) fn queries_since(&self, start: usize) -> Vec<(u32, String)> {
        self.state.queries.lock().unwrap()[start..].to_vec()
    }

    pub(super) fn sqls_since(&self, start: usize) -> Vec<String> {
        self.queries_since(start)
            .into_iter()
            .map(|(_, s)| s)
            .collect()
    }
}

impl Drop for PresetMockServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct ConnSession {
    session_id: u32,
    in_tx: bool,
    isolation: String,
    fair_locking: i64,
    lock_wait_secs: u64,
}

fn row_for_sql(sql: &str, state: &PresetMockState, sess: &ConnSession) -> Vec<ColSpec> {
    let lower = sql.to_ascii_lowercase();
    let version = state.version.lock().unwrap().clone();
    if lower.contains("transaction_isolation") && lower.contains("fair_locking") {
        vec![
            ColSpec::Str("version", version),
            ColSpec::Str("isolation", sess.isolation.clone()),
            ColSpec::I64("fair_locking", sess.fair_locking),
        ]
    } else if lower.contains("transaction_isolation") {
        vec![
            ColSpec::Str("version", version),
            ColSpec::Str("isolation", sess.isolation.clone()),
        ]
    } else if lower.contains("connection_id") && lower.contains("fair_locking") {
        vec![
            ColSpec::U64("session_id", u64::from(sess.session_id)),
            ColSpec::Str("version", version),
            ColSpec::I64("fair_locking", sess.fair_locking),
        ]
    } else if lower.contains("connection_id") {
        vec![
            ColSpec::U64("session_id", u64::from(sess.session_id)),
            ColSpec::Str("version", version),
        ]
    } else if lower.contains("innodb_lock_wait_timeout") {
        vec![ColSpec::U64("wait_secs", sess.lock_wait_secs)]
    } else if lower.contains("fair_locking") {
        vec![ColSpec::I64("fair_locking", sess.fair_locking)]
    } else if lower.contains("@@version") {
        vec![ColSpec::Str("version", version)]
    } else {
        vec![ColSpec::I64("c0", 1)]
    }
}

fn apply_set(sql: &str, state: &PresetMockState, sess: &mut ConnSession) -> Option<u16> {
    let upper = sql.trim().to_ascii_uppercase();
    if upper.contains("TRANSACTION_ISOLATION = 'READ-COMMITTED'") {
        let code = state.reject_set_code.load(Ordering::Acquire);
        if code != 0 {
            return Some(code);
        }
        if !state.ignore_isolation_set.load(Ordering::Acquire) {
            sess.isolation = "READ-COMMITTED".to_owned();
        }
    }
    if upper.contains("FAIR_LOCKING = OFF") {
        let code = state.restrict_fair_locking.load(Ordering::Acquire);
        if code != 0 {
            return Some(code);
        }
        if !state.ignore_fair_locking_set.load(Ordering::Acquire) {
            sess.fair_locking = 0;
        }
    } else if upper.contains("FAIR_LOCKING = ON") {
        let code = state.restrict_fair_locking.load(Ordering::Acquire);
        if code != 0 {
            return Some(code);
        }
        sess.fair_locking = 1;
    }
    if let Some(pos) = upper.find("INNODB_LOCK_WAIT_TIMEOUT = ") {
        let digits: String = upper[pos + 27..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(secs) = digits.parse::<u64>() {
            sess.lock_wait_secs = secs;
        }
    }
    None
}

async fn handle_conn(mut stream: TcpStream, state: Arc<PresetMockState>) -> std::io::Result<()> {
    let session_id = state.next_session_id.fetch_add(1, Ordering::AcqRel);
    let init_ver = state.version.lock().unwrap().clone();
    write_pkt(&mut stream, 0, &handshake_pkt(&init_ver, session_id)).await?;
    let (seq, _) = read_pkt(&mut stream).await?;
    write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(false)).await?;
    let mut sess = ConnSession {
        session_id,
        in_tx: false,
        isolation: "REPEATABLE-READ".to_owned(),
        fair_locking: 1,
        lock_wait_secs: 50,
    };
    let mut stmts: HashMap<u32, String> = HashMap::new();
    loop {
        let (seq, payload) = tokio::select! {
            _ = state.sever_notify.notified() => break,
            res = read_pkt(&mut stream) => match res { Ok(pkt) => pkt, Err(_) => break }
        };
        let Some((&cmd, body)) = payload.split_first() else {
            break;
        };
        match cmd {
            0x01 => break,
            0x0e => write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(sess.in_tx)).await?,
            0x03 => {
                let sql = String::from_utf8_lossy(body).into_owned();
                state
                    .queries
                    .lock()
                    .unwrap()
                    .push((session_id, sql.clone()));
                let upper = sql.trim().to_ascii_uppercase();
                if matches!(upper.as_str(), "BEGIN" | "ROLLBACK" | "COMMIT") {
                    sess.in_tx = upper == "BEGIN";
                    write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(sess.in_tx)).await?;
                } else if upper.starts_with("SET ") {
                    let pkt = apply_set(&sql, &state, &mut sess)
                        .map_or_else(|| ok_pkt(sess.in_tx), |c| err_pkt(c, "denied"));
                    write_pkt(&mut stream, seq.wrapping_add(1), &pkt).await?;
                } else if sql.to_ascii_lowercase().contains("fair_locking")
                    && state.restrict_fair_locking.load(Ordering::Acquire) != 0
                {
                    let code = state.restrict_fair_locking.load(Ordering::Acquire);
                    write_pkt(
                        &mut stream,
                        seq.wrapping_add(1),
                        &err_pkt(code, "restricted variable"),
                    )
                    .await?;
                } else {
                    let cols = row_for_sql(&sql, &state, &sess);
                    send_resultset(&mut stream, seq, &cols, false, sess.in_tx).await?;
                }
            }
            0x16 => {
                let sql = String::from_utf8_lossy(body).into_owned();
                let id = state.next_stmt_id.fetch_add(1, Ordering::AcqRel);
                let cols = row_for_sql(&sql, &state, &sess);
                stmts.insert(id, sql);
                let mut ok = vec![0];
                ok.extend_from_slice(&id.to_le_bytes());
                ok.extend_from_slice(&(cols.len() as u16).to_le_bytes());
                ok.extend_from_slice(&[0; 5]);
                let mut s = seq.wrapping_add(1);
                write_pkt(&mut stream, s, &ok).await?;
                for col in &cols {
                    s = s.wrapping_add(1);
                    write_pkt(&mut stream, s, &col_def(col)).await?;
                }
            }
            0x17 => {
                let id = u32::from_le_bytes(body[..4].try_into().unwrap());
                let sql = stmts.get(&id).cloned().unwrap_or_default();
                state
                    .queries
                    .lock()
                    .unwrap()
                    .push((session_id, sql.clone()));
                if sql.to_ascii_lowercase().contains("fair_locking")
                    && state.restrict_fair_locking.load(Ordering::Acquire) != 0
                {
                    let code = state.restrict_fair_locking.load(Ordering::Acquire);
                    write_pkt(
                        &mut stream,
                        seq.wrapping_add(1),
                        &err_pkt(code, "restricted variable"),
                    )
                    .await?;
                } else {
                    let cols = row_for_sql(&sql, &state, &sess);
                    send_resultset(&mut stream, seq, &cols, true, sess.in_tx).await?;
                }
            }
            0x19 if body.len() >= 4 => {
                stmts.remove(&u32::from_le_bytes(body[..4].try_into().unwrap()));
            }
            _ => write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(sess.in_tx)).await?,
        }
    }
    Ok(())
}
