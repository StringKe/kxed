use std::future::Future;
use std::time::Duration;

/// sqlx 交还连接时的 ping 没有期限，黑洞连接会一直占住池名额；探测超时返回 Err，
/// sqlx 因此直接丢弃连接（third_party 补丁），不发关闭报文也不等写缓冲写出。
pub(in crate::storage::sql) async fn bounded<E: From<std::io::Error>>(
    limit: Duration,
    probe: impl Future<Output = Result<bool, E>>,
) -> Result<bool, E> {
    // 残留：返回 Ok(true) 后 sqlx 仍无期限 ping 一次；只有探测通过后连接立刻黑洞时才命中，内核重传耗尽前占住一个池名额。
    match tokio::time::timeout(limit, probe).await {
        Ok(checked) => checked,
        Err(_) => Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::bounded;
    use std::io::{Error, ErrorKind};
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn release_probe_is_cut_at_the_bound_and_keeps_its_verdict_otherwise() {
        let limit = Duration::from_secs(5);
        let started = tokio::time::Instant::now();
        let hung = bounded::<Error>(limit, std::future::pending()).await;
        assert_eq!(hung.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(started.elapsed() >= limit);
        assert!(bounded::<Error>(limit, async { Ok(true) }).await.unwrap());
        assert!(!bounded::<Error>(limit, async { Ok(false) }).await.unwrap());
        let broken = bounded(limit, async { Err(Error::from(ErrorKind::BrokenPipe)) }).await;
        assert_eq!(broken.unwrap_err().kind(), ErrorKind::BrokenPipe);
    }
}
