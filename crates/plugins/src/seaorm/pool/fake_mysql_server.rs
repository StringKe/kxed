use super::mysql_release::{release_mysql, MysqlReleaseState};
use super::release::bounded_release;
use sea_orm::sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlSslMode};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

#[derive(Default)]
pub(super) struct FakeMysqlState {
    pub(super) queries: Mutex<Vec<String>>,
    pub(super) connections: AtomicUsize,
    pub(super) read_only: AtomicI64,
    pub(super) corrupt_sequence: AtomicBool,
    pub(super) hold_begin: AtomicBool,
    pub(super) begin_held: Notify,
    pub(super) release_begin: Notify,
}

pub(super) struct FakeMysqlServer {
    port: u16,
    pub(super) state: Arc<FakeMysqlState>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeMysqlServer {
    pub(super) async fn start(version: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(FakeMysqlState::default());
        let server_state = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let st = server_state.clone();
                st.connections.fetch_add(1, Ordering::AcqRel);
                tokio::spawn(async move {
                    let _ = handle_conn(stream, version, st).await;
                });
            }
        });
        Self { port, state, task }
    }

    pub(super) fn queries_since(&self, start: usize) -> Vec<String> {
        self.state.queries.lock().unwrap()[start..].to_vec()
    }

    pub(super) fn query_count(&self) -> usize {
        self.state.queries.lock().unwrap().len()
    }

    pub(super) fn connections(&self) -> usize {
        self.state.connections.load(Ordering::Acquire)
    }

    pub(super) async fn connect_pool(
        &self,
        release_state: Arc<MysqlReleaseState>,
        writable: bool,
        is_tidb: bool,
    ) -> MySqlPool {
        let opts = MySqlConnectOptions::new()
            .host("127.0.0.1")
            .port(self.port)
            .username("root")
            .timezone(None)
            .ssl_mode(MySqlSslMode::Disabled)
            .pipes_as_concat(false)
            .no_engine_substitution(false)
            .set_names(false);
        MySqlPoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .test_before_acquire(false)
            .after_release(move |connection, meta| {
                let state = release_state.clone();
                Box::pin(bounded_release(Duration::from_secs(5), async move {
                    release_mysql(connection, meta.age, writable, is_tidb, &state).await
                }))
            })
            .connect_with(opts)
            .await
            .unwrap()
    }
}

impl Drop for FakeMysqlServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_packet(stream: &mut TcpStream, seq: u8, payload: &[u8]) -> std::io::Result<()> {
    let len = payload.len();
    let header = [
        (len & 0xff) as u8,
        ((len >> 8) & 0xff) as u8,
        ((len >> 16) & 0xff) as u8,
        seq,
    ];
    stream.write_all(&header).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

async fn read_packet(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let len = (header[0] as usize) | ((header[1] as usize) << 8) | ((header[2] as usize) << 16);
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await?;
    Ok((header[3], payload))
}

fn ok_packet(in_tx: bool) -> Vec<u8> {
    let status: u16 = if in_tx { 0x0003 } else { 0x0002 };
    vec![
        0x00,
        0x00,
        0x00,
        (status & 0xff) as u8,
        (status >> 8) as u8,
        0x00,
        0x00,
    ]
}

fn lenenc_str(buf: &mut Vec<u8>, value: &str) {
    buf.push(value.len() as u8);
    buf.extend_from_slice(value.as_bytes());
}

fn column_def(name: &str, col_type: u8) -> Vec<u8> {
    let mut p = Vec::new();
    for field in ["def", "", "", "", name, name] {
        lenenc_str(&mut p, field);
    }
    p.push(0x0c);
    p.extend_from_slice(&63u16.to_le_bytes());
    p.extend_from_slice(&20u32.to_le_bytes());
    p.push(col_type);
    p.extend_from_slice(&0u16.to_le_bytes());
    p.push(0x00);
    p.extend_from_slice(&0u16.to_le_bytes());
    p
}

async fn send_i64_row(
    stream: &mut TcpStream,
    mut seq: u8,
    values: &[i64],
    in_tx: bool,
) -> std::io::Result<()> {
    seq = seq.wrapping_add(1);
    write_packet(stream, seq, &[values.len() as u8]).await?;
    for idx in 0..values.len() {
        seq = seq.wrapping_add(1);
        write_packet(stream, seq, &column_def(&format!("c{idx}"), 0x08)).await?;
    }
    let mut row = Vec::new();
    for val in values {
        lenenc_str(&mut row, &val.to_string());
    }
    seq = seq.wrapping_add(1);
    write_packet(stream, seq, &row).await?;
    let status: u16 = if in_tx { 0x0003 } else { 0x0002 };
    let eof = [
        0xfe,
        0x00,
        0x00,
        (status & 0xff) as u8,
        (status >> 8) as u8,
        0x00,
        0x00,
    ];
    seq = seq.wrapping_add(1);
    write_packet(stream, seq, &eof).await
}

fn handshake_packet(version: &str) -> Vec<u8> {
    let mut p = Vec::new();
    p.push(10);
    p.extend_from_slice(version.as_bytes());
    p.push(0);
    p.extend_from_slice(&1u32.to_le_bytes());
    p.extend_from_slice(&[1u8; 8]);
    p.push(0);
    p.extend_from_slice(&0xa200u16.to_le_bytes());
    p.push(45);
    p.extend_from_slice(&0x0002u16.to_le_bytes());
    p.extend_from_slice(&0x0108u16.to_le_bytes());
    p.push(21);
    p.extend_from_slice(&[0u8; 10]);
    p.extend_from_slice(&[2u8; 12]);
    p.push(0);
    p.extend_from_slice(b"mysql_native_password\0");
    p
}

async fn handle_conn(
    mut stream: TcpStream,
    version: &str,
    state: Arc<FakeMysqlState>,
) -> std::io::Result<()> {
    write_packet(&mut stream, 0, &handshake_packet(version)).await?;
    let (seq, _) = read_packet(&mut stream).await?;
    write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(false)).await?;
    let mut in_tx = false;
    while let Ok((seq, payload)) = read_packet(&mut stream).await {
        let Some((&cmd, body)) = payload.split_first() else {
            break;
        };
        match cmd {
            0x01 => break,
            0x0e => write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(in_tx)).await?,
            0x03 => {
                let sql = String::from_utf8_lossy(body).into_owned();
                state.queries.lock().unwrap().push(sql.clone());
                let upper = sql.trim().to_ascii_uppercase();
                if upper == "BEGIN" {
                    in_tx = true;
                    if state.hold_begin.swap(false, Ordering::AcqRel) {
                        state.begin_held.notify_one();
                        state.release_begin.notified().await;
                    }
                    write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(in_tx)).await?;
                } else if upper == "ROLLBACK" || upper == "COMMIT" {
                    in_tx = false;
                    write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(in_tx)).await?;
                } else if upper.starts_with("SET ") {
                    write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(in_tx)).await?;
                } else if upper.starts_with("SELECT CAST(") && upper.contains("AS SIGNED)") {
                    let ro = state.read_only.load(Ordering::Acquire);
                    if upper.contains("@@GLOBAL.READ_ONLY") && upper.contains(',') {
                        let n = parse_cast_number(&sql).unwrap_or(0);
                        let out = if state.corrupt_sequence.load(Ordering::Acquire) {
                            n + 99
                        } else {
                            n
                        };
                        send_i64_row(&mut stream, seq, &[out, ro], in_tx).await?;
                    } else if upper.contains("@@GLOBAL.READ_ONLY") {
                        send_i64_row(&mut stream, seq, &[ro], in_tx).await?;
                    } else {
                        let n = parse_cast_number(&sql).unwrap_or(0);
                        let out = if state.corrupt_sequence.load(Ordering::Acquire) {
                            n + 99
                        } else {
                            n
                        };
                        send_i64_row(&mut stream, seq, &[out], in_tx).await?;
                    }
                } else {
                    send_i64_row(&mut stream, seq, &[1], in_tx).await?;
                }
            }
            _ => write_packet(&mut stream, seq.wrapping_add(1), &ok_packet(in_tx)).await?,
        }
    }
    Ok(())
}

fn parse_cast_number(sql: &str) -> Option<i64> {
    let start = sql.find("CAST(")? + 5;
    let rest = &sql[start..];
    let end = rest.find(' ')?;
    rest[..end].parse::<i64>().ok()
}
