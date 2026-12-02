use crate::mock_server::MockMessage;
use tokio::io::{AsyncWrite, AsyncWriteExt};

pub async fn handle_list<W: AsyncWrite + Unpin>(
    w: &mut W,
    cmd: &str,
    snap: &[(MockMessage, bool)],
) {
    if let Some(num) = cmd
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
    {
        if let Some((msg, false)) = num.checked_sub(1).and_then(|i| snap.get(i)) {
            let _ = w
                .write_all(format!("+OK {num} {}\r\n", msg.raw.len()).as_bytes())
                .await;
        } else {
            let _ = w.write_all(b"-ERR no such message\r\n").await;
        }
        return;
    }
    let mut out = String::from("+OK scan listing follows\r\n");
    for (idx, (msg, del)) in snap.iter().enumerate() {
        if !del {
            out.push_str(&format!("{} {}\r\n", idx + 1, msg.raw.len()));
        }
    }
    out.push_str(".\r\n");
    let _ = w.write_all(out.as_bytes()).await;
}

pub async fn handle_uidl<W: AsyncWrite + Unpin>(
    w: &mut W,
    cmd: &str,
    snap: &[(MockMessage, bool)],
) {
    if let Some(num) = cmd
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
    {
        if let Some((msg, false)) = num.checked_sub(1).and_then(|i| snap.get(i)) {
            let _ = w
                .write_all(format!("+OK {num} {}\r\n", msg.uid).as_bytes())
                .await;
        } else {
            let _ = w.write_all(b"-ERR no such message\r\n").await;
        }
        return;
    }
    let mut out = String::from("+OK unique-id listing follows\r\n");
    for (idx, (msg, del)) in snap.iter().enumerate() {
        if !del {
            out.push_str(&format!("{} {}\r\n", idx + 1, msg.uid));
        }
    }
    out.push_str(".\r\n");
    let _ = w.write_all(out.as_bytes()).await;
}

pub async fn handle_top<W: AsyncWrite + Unpin>(w: &mut W, cmd: &str, snap: &[(MockMessage, bool)]) {
    let mut parts = cmd.split_whitespace();
    let num = parts.nth(1).and_then(|s| s.parse::<usize>().ok());
    let lines = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let Some((msg, false)) = num.and_then(|n| n.checked_sub(1)).and_then(|i| snap.get(i)) else {
        let _ = w.write_all(b"-ERR no such message\r\n").await;
        return;
    };
    let text = String::from_utf8_lossy(&msg.raw);
    let mut out = String::from("+OK top follows\r\n");
    if let Some(pos) = text.find("\r\n\r\n") {
        out.push_str(&text[..pos + 4]);
        for line in text[pos + 4..].lines().take(lines) {
            out.push_str(line);
            out.push_str("\r\n");
        }
    } else {
        out.push_str(&text);
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    let _ = w.write_all(out.as_bytes()).await;
}

pub async fn handle_retr<W: AsyncWrite + Unpin>(
    w: &mut W,
    cmd: &str,
    snap: &[(MockMessage, bool)],
) {
    let num = cmd
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok());
    let Some((msg, false)) = num.and_then(|n| n.checked_sub(1)).and_then(|i| snap.get(i)) else {
        let _ = w.write_all(b"-ERR no such message\r\n").await;
        return;
    };
    let _ = w
        .write_all(format!("+OK {} octets\r\n", msg.raw.len()).as_bytes())
        .await;
    let _ = w.write_all(&msg.raw).await;
    let _ = w.write_all(b"\r\n.\r\n").await;
}
