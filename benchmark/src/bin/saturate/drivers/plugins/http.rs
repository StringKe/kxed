use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const READ_LIMIT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

pub(super) struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// HTTP/1.1 keep-alive 客户端：每请求新建连接会在 60s 内耗尽 macOS 回环的临时端口。
pub(super) struct Client {
    addr: SocketAddr,
    idle: Mutex<Vec<TcpStream>>,
}

impl Client {
    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            idle: Mutex::new(Vec::new()),
        }
    }

    /// `headers` 为除 Host 与 Content-Length 以外的请求头；带 body 时一律走 `Expect: 100-continue`，服务端在读 body 之前拒绝（413、429）就不会留下未读字节，也就不会因 RST 丢掉拒绝响应。
    pub async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<Reply, String> {
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\n", self.addr);
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            head.push_str(&format!(
                "Content-Length: {}\r\nExpect: 100-continue\r\n",
                body.len()
            ));
        }
        head.push_str("\r\n");
        let pooled = self.take();
        let reused = pooled.is_some();
        let stream = match pooled {
            Some(stream) => stream,
            None => self.connect().await?,
        };
        match exchange(stream, head.as_bytes(), body).await {
            Ok((reply, keep)) => {
                if let Some(stream) = keep {
                    self.put(stream);
                }
                Ok(reply)
            }
            // 服务端可能已关闭空闲的复用连接；只对复用连接重试一次。
            Err(Failure::BeforeReply(_)) if reused => {
                let stream = self.connect().await?;
                let (reply, keep) = exchange(stream, head.as_bytes(), body)
                    .await
                    .map_err(Failure::into_message)?;
                if let Some(stream) = keep {
                    self.put(stream);
                }
                Ok(reply)
            }
            Err(failure) => Err(failure.into_message()),
        }
    }

    pub fn close_idle(&self) {
        self.idle
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    fn take(&self) -> Option<TcpStream> {
        self.idle
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop()
    }

    fn put(&self, stream: TcpStream) {
        self.idle
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(stream);
    }

    async fn connect(&self) -> Result<TcpStream, String> {
        let stream = TcpStream::connect(self.addr)
            .await
            .map_err(|error| format!("HTTP connect: {error}"))?;
        stream
            .set_nodelay(true)
            .map_err(|error| format!("HTTP nodelay: {error}"))?;
        Ok(stream)
    }
}

enum Failure {
    BeforeReply(String),
    AfterReply(String),
}

impl Failure {
    fn into_message(self) -> String {
        match self {
            Self::BeforeReply(message) | Self::AfterReply(message) => message,
        }
    }
}

async fn exchange(
    mut stream: TcpStream,
    head: &[u8],
    body: Option<&[u8]>,
) -> Result<(Reply, Option<TcpStream>), Failure> {
    stream
        .write_all(head)
        .await
        .map_err(|error| Failure::BeforeReply(format!("HTTP write: {error}")))?;
    let mut buffer = Vec::new();
    let mut reply = read_reply(&mut stream, &mut buffer, true).await?;
    if let Some(body) = body {
        if reply.status != 100 {
            return Ok((reply, None));
        }
        stream
            .write_all(body)
            .await
            .map_err(|error| Failure::AfterReply(format!("HTTP body write: {error}")))?;
        reply = read_reply(&mut stream, &mut buffer, false).await?;
    }
    let close = reply
        .header("connection")
        .is_some_and(|value| value.eq_ignore_ascii_case("close"));
    Ok((reply, (!close && buffer.is_empty()).then_some(stream)))
}

/// 从 `buffer` 已有字节与 socket 读取一条完整响应，响应之后多出的字节留在 `buffer`。
async fn read_reply(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
    first: bool,
) -> Result<Reply, Failure> {
    let boundary = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position;
        }
        let untouched = first && buffer.is_empty();
        if let Err(message) = read_more(stream, buffer).await {
            return Err(if untouched {
                Failure::BeforeReply(message)
            } else {
                Failure::AfterReply(message)
            });
        }
    };
    let head = String::from_utf8(buffer[..boundary].to_vec())
        .map_err(|_| Failure::AfterReply("HTTP head is not UTF-8".into()))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| Failure::AfterReply("HTTP status line is invalid".into()))?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect::<Vec<_>>();
    buffer.drain(..boundary + 4);
    let mut reply = Reply {
        status,
        headers,
        body: Vec::new(),
    };
    if status == 100 {
        return Ok(reply);
    }
    let length = match reply.header("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| Failure::AfterReply("HTTP Content-Length is invalid".into()))?,
        None if reply.header("transfer-encoding").is_some() => {
            return Err(Failure::AfterReply(
                "chunked HTTP responses are not supported".into(),
            ));
        }
        None => 0,
    };
    if length > MAX_RESPONSE_BYTES {
        return Err(Failure::AfterReply("HTTP response exceeded 1 MiB".into()));
    }
    while buffer.len() < length {
        read_more(stream, buffer)
            .await
            .map_err(Failure::AfterReply)?;
    }
    reply.body = buffer.drain(..length).collect();
    Ok(reply)
}

async fn read_more(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> Result<(), String> {
    let mut chunk = vec![0_u8; 16 * 1024].into_boxed_slice();
    let read = tokio::time::timeout(READ_LIMIT, stream.read(&mut chunk))
        .await
        .map_err(|_| format!("HTTP response exceeded {READ_LIMIT:?}"))?
        .map_err(|error| format!("HTTP read: {error}"))?;
    if read == 0 {
        return Err("HTTP connection closed before a complete response".into());
    }
    buffer.extend_from_slice(&chunk[..read]);
    Ok(())
}
