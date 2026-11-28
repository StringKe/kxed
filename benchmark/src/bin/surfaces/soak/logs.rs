use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::task::JoinHandle;

const ECHOED: usize = 3;

/// 统计 worker stderr 中 WARN 与 ERROR 级别的框架日志行；稳态负载下任何一行都说明有未被窗口指标覆盖的故障。
pub(crate) fn count(
    label: String,
    stderr: impl AsyncRead + Unpin + Send + 'static,
) -> JoinHandle<(u64, Option<String>)> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        let (mut flagged, mut first) = (0u64, None);
        while let Ok(Some(line)) = lines.next_line().await {
            if matches!(line.split_whitespace().nth(1), Some("WARN" | "ERROR")) {
                flagged += 1;
                if flagged as usize <= ECHOED {
                    eprintln!("{label} {line}");
                }
                first.get_or_insert(line);
            }
        }
        (flagged, first)
    })
}
