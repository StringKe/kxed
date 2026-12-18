use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) enum ColSpec {
    U64(&'static str, u64),
    I64(&'static str, i64),
    Str(&'static str, String),
}

pub(super) async fn write_pkt(
    stream: &mut TcpStream,
    seq: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    let n = payload.len();
    let hdr = [
        (n & 0xff) as u8,
        ((n >> 8) & 0xff) as u8,
        ((n >> 16) & 0xff) as u8,
        seq,
    ];
    stream.write_all(&hdr).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

pub(super) async fn read_pkt(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 4];
    stream.read_exact(&mut hdr).await?;
    let len = (hdr[0] as usize) | ((hdr[1] as usize) << 8) | ((hdr[2] as usize) << 16);
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await?;
    Ok((hdr[3], payload))
}

pub(super) fn ok_pkt(in_tx: bool) -> Vec<u8> {
    let st: u16 = if in_tx { 0x0003 } else { 0x0002 };
    vec![0, 0, 0, (st & 0xff) as u8, (st >> 8) as u8, 0, 0]
}

pub(super) fn err_pkt(code: u16, msg: &str) -> Vec<u8> {
    let mut p = vec![0xff];
    p.extend_from_slice(&code.to_le_bytes());
    p.extend_from_slice(b"#HY000");
    p.extend_from_slice(msg.as_bytes());
    p
}

fn lenenc(buf: &mut Vec<u8>, s: &str) {
    buf.push(s.len() as u8);
    buf.extend_from_slice(s.as_bytes());
}

pub(super) fn col_def(col: &ColSpec) -> Vec<u8> {
    let (name, ty, flags): (&str, u8, u16) = match col {
        ColSpec::U64(n, _) => (n, 0x08, 0x0020),
        ColSpec::I64(n, _) => (n, 0x08, 0x0000),
        ColSpec::Str(n, _) => (n, 0xfd, 0x0000),
    };
    let mut p = Vec::new();
    for field in ["def", "", "", "", name, name] {
        lenenc(&mut p, field);
    }
    p.extend_from_slice(&[0x0c, 45, 0, 255, 0, 0, 0, ty]);
    p.extend_from_slice(&flags.to_le_bytes());
    p.extend_from_slice(&[0, 0, 0]);
    p
}

pub(super) fn handshake_pkt(version: &str, session_id: u32) -> Vec<u8> {
    let mut p = vec![10];
    p.extend_from_slice(version.as_bytes());
    p.push(0);
    p.extend_from_slice(&session_id.to_le_bytes());
    p.extend_from_slice(&[1u8; 8]);
    p.extend_from_slice(&[0, 0x00, 0xa2, 45, 0x02, 0x00, 0x08, 0x01, 21]);
    p.extend_from_slice(&[0u8; 10]);
    p.extend_from_slice(&[2u8; 12]);
    p.push(0);
    p.extend_from_slice(b"mysql_native_password\0");
    p
}

pub(super) async fn send_resultset(
    stream: &mut TcpStream,
    mut seq: u8,
    cols: &[ColSpec],
    binary: bool,
    in_tx: bool,
) -> std::io::Result<()> {
    seq = seq.wrapping_add(1);
    write_pkt(stream, seq, &[cols.len() as u8]).await?;
    for col in cols {
        seq = seq.wrapping_add(1);
        write_pkt(stream, seq, &col_def(col)).await?;
    }
    let mut row = Vec::new();
    if binary {
        row.push(0);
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
