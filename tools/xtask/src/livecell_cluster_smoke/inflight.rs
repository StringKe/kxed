//! 上传途中 SIGKILL page owner：非 owner 节点已向 owner 取得票据、还在收 body 时 owner 死掉，上传必须有界失败，共享目录里不留这次写下的文件。

use super::assert::{metric_value, MountedPage};
use crate::protocol::{self, http};
use anyhow::{ensure, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

const NAME: &str = "killed.png";
const BODY_BYTES: usize = 256 * 1024;
/// owner 死后接入节点要等 commit 的 ask 失败才回复，读期限留出 Fabric 判定离线的时间。
const READ_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct InFlight {
    stream: TcpStream,
    rest: Vec<u8>,
}

/// 发出请求头与一半 body；UploadAuth 在读 body 之前完成，`upload_auth` 的 ok 计数涨 1 说明票据已在 owner 上挂好，此后的 SIGKILL 落在读 body 与 commit 之间。
pub(super) fn start(port: u16, page: &MountedPage) -> Result<InFlight> {
    let before = upload_auth_ok(port)?;
    let body = vec![b'k'; BODY_BYTES];
    let (head, rest) = body.split_at(BODY_BYTES / 2);
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let request = format!(
        "POST /_livecell/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Length: {BODY_BYTES}\r\nx-kxed-page: {}\r\nx-kxed-connection: {}\r\nx-kxed-csrf: {}\r\nx-kxed-guard: {}\r\nx-kxed-revision: 0\r\nx-kxed-upload-field: field%3Aavatar\r\nx-kxed-upload-name: {NAME}\r\nx-kxed-upload-type: image%2Fpng\r\n\r\n",
        page.token, page.connection, page.csrf, page.guard
    );
    stream.write_all(request.as_bytes())?;
    stream.write_all(head)?;
    stream.flush()?;
    protocol::retry(
        "upload ticket on the owner",
        Duration::from_secs(15),
        || {
            ensure!(
                upload_auth_ok(port)? > before,
                "the owner has not granted the upload ticket yet"
            );
            Ok(())
        },
    )?;
    Ok(InFlight {
        stream,
        rest: rest.to_vec(),
    })
}

impl InFlight {
    /// 补完 body 并读回复：commit 找不到 owner，不能是 200。
    pub(super) fn finish(mut self) -> Result<()> {
        let started = Instant::now();
        self.stream.write_all(&self.rest)?;
        let mut raw = Vec::new();
        self.stream
            .read_to_end(&mut raw)
            .context("the upload whose owner was killed never answered")?;
        let response = http::parse(&raw)?;
        ensure!(
            response.status != 200,
            "the upload whose owner was killed still returned 200: {}",
            String::from_utf8_lossy(&response.body)
        );
        println!(
            "upload: owner SIGKILLed mid-body, upload answered {} after {}ms",
            response.status,
            started.elapsed().as_millis()
        );
        Ok(())
    }
}

/// handler 已写下的文件在 commit 失败后由接入节点的后台 cleanup 经 `on_discard` 删除，`.` 开头的临时文件也不能留下。
pub(super) fn assert_no_partial_file(shared_dir: &Path) -> Result<()> {
    let started = Instant::now();
    protocol::retry(
        "discard of the failed upload",
        Duration::from_secs(15),
        || {
            for entry in std::fs::read_dir(shared_dir)? {
                let name = entry?.file_name();
                let name = name.to_string_lossy();
                ensure!(
                    !name.contains(NAME) && (!name.starts_with('.') || name == ".upload.lock"),
                    "the upload whose owner was killed left {name} in the shared directory"
                );
            }
            Ok(())
        },
    )?;
    println!(
        "upload: the written file was discarded {}ms after the failed reply",
        started.elapsed().as_millis()
    );
    Ok(())
}

fn upload_auth_ok(port: u16) -> Result<f64> {
    let response = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    let series = "kxed_livecell_forward_total{operation=\"upload_auth\",outcome=\"ok\"}";
    Ok(metric_value(std::str::from_utf8(&response.body)?, series).unwrap_or(0.0))
}
