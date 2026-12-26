/// 在阻塞线程上取一次 aws-lc 随机数，让全进程只做一次的熵源初始化在应用就绪前完成。
/// 初始化同步耗时数十毫秒，不提前做就由首个用到它的请求或 TLS 握手占住异步线程。没有启用 aws-lc 时不做任何事。
#[cfg(feature = "aws-lc-rng")]
pub async fn warm_up() {
    let filled = tokio::task::spawn_blocking(|| aws_lc_rs::rand::fill(&mut [0u8; 1]).is_ok()).await;
    if !matches!(filled, Ok(true)) {
        tracing::warn!("aws-lc random source warm-up failed; the first use initializes it instead");
    }
}

/// 没有启用 aws-lc，不需要预热。
#[cfg(not(feature = "aws-lc-rng"))]
pub async fn warm_up() {}
