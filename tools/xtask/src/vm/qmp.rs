use super::layout::Guest;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const IO_LIMIT: Duration = Duration::from_secs(5);

pub struct Session {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

/// QMP 一次只接受一个连接：用完立即释放，控制器 guest 经宿主别名发 `stop` 与 `cont` 时才不会被占住。
pub fn connect(guest: Guest) -> Result<Session> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, guest.qmp_port()));
    let stream = TcpStream::connect_timeout(&address, IO_LIMIT)
        .with_context(|| format!("qmp of {} is not reachable", guest.name))?;
    stream.set_read_timeout(Some(IO_LIMIT))?;
    stream.set_write_timeout(Some(IO_LIMIT))?;
    let mut session = Session {
        reader: BufReader::new(stream.try_clone()?),
        writer: stream,
    };
    session.greeting()?;
    session.call("qmp_capabilities")?;
    Ok(session)
}

impl Session {
    fn greeting(&mut self) -> Result<()> {
        let mut line = String::new();
        self.reader.read_line(&mut line)?;
        let value: Value = serde_json::from_str(&line).context("qmp greeting")?;
        value
            .get("QMP")
            .map(|_| ())
            .ok_or_else(|| anyhow!("unexpected qmp greeting: {line}"))
    }

    /// 异步事件（STOP、RESUME 等）会插在应答之间，只认带 `return` 或 `error` 的那一行。
    pub fn call(&mut self, command: &str) -> Result<Value> {
        let request = json!({"execute": command});
        writeln!(self.writer, "{request}")?;
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line)? == 0 {
                bail!("qmp closed while waiting for {command}");
            }
            let value: Value = serde_json::from_str(&line)?;
            if let Some(error) = value.get("error") {
                bail!("qmp {command} failed: {error}");
            }
            if let Some(result) = value.get("return") {
                return Ok(result.clone());
            }
        }
    }
}

pub fn execute(guest: Guest, command: &str) -> Result<Value> {
    connect(guest)?.call(command)
}

/// `running`、`paused` 等 qemu 自己报告的运行状态。
pub fn status(guest: Guest) -> Result<String> {
    let value = execute(guest, "query-status")?;
    value
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("query-status returned {value}"))
}
