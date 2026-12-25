use super::{CancellableTransaction, TransactionTimeoutOptions, transaction_for};
use crate::seaorm::DatabaseConfig;
use kxed_core::ConfigLoader;
use sea_orm::{Database, DatabaseConnection};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Default)]
struct MockState {
    version: Mutex<String>,
    fair_locking: AtomicI64,
    unknown_fair_locking: AtomicBool,
    fail_combined_code: AtomicU16,
    next_stmt_id: AtomicU32,
    queries: Mutex<Vec<String>>,
}

struct MockMysqlServer {
    port: u16,
    state: Arc<MockState>,
    task: tokio::task::JoinHandle<()>,
}

impl MockMysqlServer {
    async fn start(version: &str, fair_locking: i64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(MockState {
            version: Mutex::new(version.to_owned()),
            fair_locking: AtomicI64::new(fair_locking),
            next_stmt_id: AtomicU32::new(1),
            ..MockState::default()
        });
        let server_state = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let st = server_state.clone();
                tokio::spawn(async move {
                    let _ = handle_conn(stream, st).await;
                });
            }
        });
        Self { port, state, task }
    }

    fn url(&self) -> String {
        let port = self.port;
        format!("mysql://root:@127.0.0.1:{port}/test?ssl-mode=DISABLED")
    }

    async fn connect_via_config(&self) -> DatabaseConnection {
        let cfg = ConfigLoader::testing()
            .with_override("database.url", self.url())
            .unwrap()
            .with_override("database.max_connections", 1)
            .unwrap()
            .with_override("database.min_connections", 1)
            .unwrap()
            .with_override("database.release_ping_timeout", "5s")
            .unwrap()
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap();
        cfg.connect().await.unwrap()
    }

    fn mark(&self) -> usize {
        self.state.queries.lock().unwrap().len()
    }

    fn queries_since(&self, start: usize) -> Vec<String> {
        self.state.queries.lock().unwrap()[start..].to_vec()
    }

    fn selects_since(&self, start: usize) -> Vec<String> {
        self.queries_since(start)
            .into_iter()
            .filter(|q| q.trim_start().to_ascii_uppercase().starts_with("SELECT "))
            .collect()
    }

    fn set_version(&self, version: &str) {
        *self.state.version.lock().unwrap() = version.to_owned();
    }
}

impl Drop for MockMysqlServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_pkt(stream: &mut TcpStream, seq: u8, payload: &[u8]) -> std::io::Result<()> {
    let n = payload.len();
    stream
        .write_all(&[
            (n & 0xff) as u8,
            ((n >> 8) & 0xff) as u8,
            ((n >> 16) & 0xff) as u8,
            seq,
        ])
        .await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

async fn read_pkt(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 4];
    stream.read_exact(&mut hdr).await?;
    let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await?;
    Ok((hdr[3], payload))
}

fn ok_pkt(in_tx: bool) -> Vec<u8> {
    let st: u16 = if in_tx { 0x0003 } else { 0x0002 };
    vec![0x00, 0x00, 0x00, (st & 0xff) as u8, (st >> 8) as u8, 0, 0]
}

fn err_pkt(code: u16, msg: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(9 + msg.len());
    p.push(0xff);
    p.extend_from_slice(&code.to_le_bytes());
    p.extend_from_slice(b"#HY000");
    p.extend_from_slice(msg.as_bytes());
    p
}

fn lenenc(buf: &mut Vec<u8>, s: &str) {
    buf.push(s.len() as u8);
    buf.extend_from_slice(s.as_bytes());
}

fn col_def(name: &str, col_type: u8, flags: u16) -> Vec<u8> {
    let mut p = Vec::new();
    for field in ["def", "", "", "", name, name] {
        lenenc(&mut p, field);
    }
    p.extend_from_slice(&[0x0c, 45, 0, 255, 0, 0, 0, col_type]);
    p.extend_from_slice(&flags.to_le_bytes());
    p.extend_from_slice(&[0, 0, 0]);
    p
}

fn handshake_pkt(version: &str) -> Vec<u8> {
    let mut p = vec![10];
    p.extend_from_slice(version.as_bytes());
    p.push(0);
    p.extend_from_slice(&42u32.to_le_bytes());
    p.extend_from_slice(&[1u8; 8]);
    p.extend_from_slice(&[0, 0x00, 0xa2, 45, 0x02, 0x00, 0x08, 0x01, 21]);
    p.extend_from_slice(&[0u8; 10]);
    p.extend_from_slice(&[2u8; 12]);
    p.push(0);
    p.extend_from_slice(b"mysql_native_password\0");
    p
}

enum ColSpec {
    U64(&'static str, u64),
    I64(&'static str, i64),
    Str(&'static str, String),
}

fn sql_error_code(sql: &str, state: &MockState) -> Option<u16> {
    let lower = sql.to_ascii_lowercase();
    if lower.contains("fair_locking") {
        let code = state.fail_combined_code.load(Ordering::Acquire);
        if code != 0 && lower.contains("connection_id") {
            return Some(code);
        }
        if state.unknown_fair_locking.load(Ordering::Acquire) {
            return Some(1193);
        }
    }
    None
}

fn row_for_sql(sql: &str, state: &MockState) -> Vec<ColSpec> {
    let lower = sql.to_ascii_lowercase();
    let version = state.version.lock().unwrap().clone();
    let fair = state.fair_locking.load(Ordering::Acquire);
    if lower.contains("connection_id") && lower.contains("fair_locking") {
        vec![
            ColSpec::U64("session_id", 42),
            ColSpec::Str("version", version),
            ColSpec::I64("fair_locking", fair),
        ]
    } else if lower.contains("connection_id") {
        vec![
            ColSpec::U64("session_id", 42),
            ColSpec::Str("version", version),
        ]
    } else if lower.contains("fair_locking") {
        vec![ColSpec::I64("fair_locking", fair)]
    } else if lower.contains("@@version") {
        vec![ColSpec::Str("version", version)]
    } else {
        vec![ColSpec::I64("c0", 1)]
    }
}

fn col_meta(col: &ColSpec) -> (&'static str, u8, u16) {
    match col {
        ColSpec::U64(n, _) => (*n, 0x08, 0x0020),
        ColSpec::I64(n, _) => (*n, 0x08, 0x0000),
        ColSpec::Str(n, _) => (*n, 0xfd, 0x0000),
    }
}

async fn send_resultset(
    stream: &mut TcpStream,
    mut seq: u8,
    cols: &[ColSpec],
    binary: bool,
    in_tx: bool,
) -> std::io::Result<()> {
    seq = seq.wrapping_add(1);
    write_pkt(stream, seq, &[cols.len() as u8]).await?;
    for col in cols {
        let (name, ty, flags) = col_meta(col);
        seq = seq.wrapping_add(1);
        write_pkt(stream, seq, &col_def(name, ty, flags)).await?;
    }
    let mut row = Vec::new();
    if binary {
        row.push(0x00);
        row.extend(std::iter::repeat_n(0u8, (cols.len() + 9) / 8));
    }
    for col in cols {
        match (binary, col) {
            (true, ColSpec::U64(_, v)) => row.extend_from_slice(&v.to_le_bytes()),
            (true, ColSpec::I64(_, v)) => row.extend_from_slice(&v.to_le_bytes()),
            (false, ColSpec::U64(_, v)) => lenenc(&mut row, &v.to_string()),
            (false, ColSpec::I64(_, v)) => lenenc(&mut row, &v.to_string()),
            (_, ColSpec::Str(_, s)) => lenenc(&mut row, s),
        }
    }
    seq = seq.wrapping_add(1);
    write_pkt(stream, seq, &row).await?;
    let st: u16 = if in_tx { 0x0003 } else { 0x0002 };
    let eof = [0xfe, 0, 0, (st & 0xff) as u8, (st >> 8) as u8, 0, 0];
    write_pkt(stream, seq.wrapping_add(1), &eof).await
}

async fn handle_conn(mut stream: TcpStream, state: Arc<MockState>) -> std::io::Result<()> {
    let init_ver = state.version.lock().unwrap().clone();
    write_pkt(&mut stream, 0, &handshake_pkt(&init_ver)).await?;
    let (seq, _) = read_pkt(&mut stream).await?;
    write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(false)).await?;
    let mut in_tx = false;
    let mut stmts: HashMap<u32, String> = HashMap::new();
    while let Ok((seq, payload)) = read_pkt(&mut stream).await {
        let Some((&cmd, body)) = payload.split_first() else {
            break;
        };
        match cmd {
            0x01 => break,
            0x0e => write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(in_tx)).await?,
            0x03 => {
                let sql = String::from_utf8_lossy(body).into_owned();
                state.queries.lock().unwrap().push(sql.clone());
                let upper = sql.trim().to_ascii_uppercase();
                if upper == "BEGIN" || upper == "ROLLBACK" || upper == "COMMIT" {
                    in_tx = upper == "BEGIN";
                    write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(in_tx)).await?;
                } else if upper.starts_with("SET ") {
                    if upper.contains("FAIR_LOCKING = OFF") {
                        state.fair_locking.store(0, Ordering::Release);
                    } else if upper.contains("FAIR_LOCKING = ON") {
                        state.fair_locking.store(1, Ordering::Release);
                    }
                    write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(in_tx)).await?;
                } else if let Some(code) = sql_error_code(&sql, &state) {
                    write_pkt(&mut stream, seq.wrapping_add(1), &err_pkt(code, "err")).await?;
                } else {
                    let cols = row_for_sql(&sql, &state);
                    send_resultset(&mut stream, seq, &cols, false, in_tx).await?;
                }
            }
            0x16 => {
                let sql = String::from_utf8_lossy(body).into_owned();
                if let Some(code) = sql_error_code(&sql, &state) {
                    state.queries.lock().unwrap().push(sql);
                    write_pkt(&mut stream, seq.wrapping_add(1), &err_pkt(code, "err")).await?;
                    continue;
                }
                let id = state.next_stmt_id.fetch_add(1, Ordering::AcqRel);
                let cols = row_for_sql(&sql, &state);
                stmts.insert(id, sql);
                let mut ok = vec![0x00];
                ok.extend_from_slice(&id.to_le_bytes());
                ok.extend_from_slice(&(cols.len() as u16).to_le_bytes());
                ok.extend_from_slice(&[0, 0, 0, 0, 0]);
                let mut s = seq.wrapping_add(1);
                write_pkt(&mut stream, s, &ok).await?;
                for col in &cols {
                    let (name, ty, flags) = col_meta(col);
                    s = s.wrapping_add(1);
                    write_pkt(&mut stream, s, &col_def(name, ty, flags)).await?;
                }
            }
            0x17 => {
                let id = u32::from_le_bytes(body[..4].try_into().unwrap());
                let sql = stmts.get(&id).cloned().unwrap_or_default();
                state.queries.lock().unwrap().push(sql.clone());
                if let Some(code) = sql_error_code(&sql, &state) {
                    write_pkt(&mut stream, seq.wrapping_add(1), &err_pkt(code, "err")).await?;
                } else {
                    let cols = row_for_sql(&sql, &state);
                    send_resultset(&mut stream, seq, &cols, true, in_tx).await?;
                }
            }
            0x19 => {
                if body.len() >= 4 {
                    let id = u32::from_le_bytes(body[..4].try_into().unwrap());
                    stmts.remove(&id);
                }
            }
            _ => write_pkt(&mut stream, seq.wrapping_add(1), &ok_pkt(in_tx)).await?,
        }
    }
    Ok(())
}

#[tokio::test]
async fn tidb_pool_via_config_combines_session_reads_from_first_registration() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v8.5.8", 1).await;
    let db = server.connect_via_config().await;

    let mark = server.mark();
    let tx = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx.can_confirm_after_cancel());
    let reg_queries = server.queries_since(mark);
    let selects = server.selects_since(mark);
    assert_eq!(
        selects.len(),
        1,
        "expected 1 merged SELECT, got {selects:?}"
    );
    assert!(selects[0].contains("CONNECTION_ID()") && selects[0].contains("fair_locking"));
    assert!(
        reg_queries
            .iter()
            .any(|q| q.contains("SET SESSION tidb_pessimistic_txn_fair_locking = OFF"))
    );
    assert_eq!(server.state.fair_locking.load(Ordering::Acquire), 0);

    tx.commit().await.unwrap();
    assert_eq!(server.state.fair_locking.load(Ordering::Acquire), 1);

    server.state.fair_locking.store(0, Ordering::Release);
    let mark = server.mark();
    let tx = CancellableTransaction::begin_on(&db).await.unwrap();
    let reg_queries = server.queries_since(mark);
    assert_eq!(server.selects_since(mark).len(), 1);
    assert!(reg_queries.iter().all(|q| !q.starts_with("SET ")));
    tx.rollback().await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn raw_tidb_pool_learns_dialect_and_combines_subsequent_registrations() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v8.5.8", 1).await;
    let db = Database::connect(server.url()).await.unwrap();

    let mark1 = server.mark();
    let tx1 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert_eq!(server.selects_since(mark1).len(), 2);
    tx1.rollback().await.unwrap();

    let mark2 = server.mark();
    let tx2 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx2.can_confirm_after_cancel());
    let selects2 = server.selects_since(mark2);
    assert_eq!(
        selects2.len(),
        1,
        "2nd registration must merge: {selects2:?}"
    );
    assert!(selects2[0].contains("fair_locking"));
    tx2.rollback().await.unwrap();

    let mark3 = server.mark();
    transaction_for(
        &db,
        TransactionTimeoutOptions::new(Duration::from_secs(2)),
        |_| async { Ok(()) },
    )
    .await
    .unwrap();
    let selects3 = server.selects_since(mark3);
    assert_eq!(
        selects3.len(),
        1,
        "transaction_for must also merge: {selects3:?}"
    );
    db.close().await.unwrap();
}

#[tokio::test]
async fn mysql_pool_never_queries_tidb_fair_locking() {
    let server = MockMysqlServer::start("8.0.39", 1).await;
    let db = server.connect_via_config().await;

    for _ in 0..2 {
        let mark = server.mark();
        let tx = CancellableTransaction::begin_on(&db).await.unwrap();
        assert!(tx.can_confirm_after_cancel());
        let issued = server.queries_since(mark);
        assert_eq!(server.selects_since(mark).len(), 1);
        assert!(issued.iter().all(|q| !q.contains("fair_locking")));
        tx.rollback().await.unwrap();
    }
    db.close().await.unwrap();
}

#[tokio::test]
async fn tidb_hinted_pool_falls_back_on_1193_and_caches_downgrade() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v6.0.0", 1).await;
    let db = server.connect_via_config().await;
    server
        .state
        .unknown_fair_locking
        .store(true, Ordering::Release);

    let mark1 = server.mark();
    let tx1 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx1.can_confirm_after_cancel());
    let selects1 = server.selects_since(mark1);
    assert_eq!(
        selects1.len(),
        2,
        "1193 fallback must run combined once then base without redundant fair_locking read: {selects1:?}"
    );
    assert!(selects1[0].contains("fair_locking"));
    assert!(!selects1[1].contains("fair_locking"));
    tx1.rollback().await.unwrap();

    let mark2 = server.mark();
    let tx2 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx2.can_confirm_after_cancel());
    let selects2 = server.selects_since(mark2);
    assert_eq!(
        selects2.len(),
        1,
        "subsequent registration must skip 1193: {selects2:?}"
    );
    assert!(!selects2[0].contains("fair_locking"));
    tx2.rollback().await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn tidb_hinted_pool_respects_actual_mysql_version_and_downgrades() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v8.5.8", 1).await;
    let db = server.connect_via_config().await;
    server.set_version("8.0.39");

    let mark1 = server.mark();
    let tx1 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(tx1.can_confirm_after_cancel());
    let issued1 = server.queries_since(mark1);
    assert!(issued1.iter().all(|q| !q.starts_with("SET ")));
    tx1.rollback().await.unwrap();

    let mark2 = server.mark();
    let tx2 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(tx2.can_confirm_after_cancel());
    let issued2 = server.queries_since(mark2);
    assert!(issued2.iter().all(|q| !q.contains("fair_locking")));
    tx2.rollback().await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn tidb_hinted_pool_propagates_non_1193_error_without_fallback() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v8.5.8", 1).await;
    let db = server.connect_via_config().await;
    server
        .state
        .fail_combined_code
        .store(1205, Ordering::Release);

    let mark = server.mark();
    let err = CancellableTransaction::begin_on(&db).await.unwrap_err();
    assert!(!err.to_string().is_empty());
    let selects = server.selects_since(mark);
    assert_eq!(
        selects.len(),
        1,
        "non-1193 error must not fall back: {selects:?}"
    );
    db.close().await.unwrap();
}
