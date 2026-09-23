pub const ROUNDS: u64 = 4_000_000;

pub async fn run(sequence: u64) -> u64 {
    let mut value = initial(sequence);
    // 分段让出执行权以保留控制面的响应，不引入 sleep、I/O 或额外工作线程。
    for chunk in 0..64 {
        value = calculate(value, ROUNDS * chunk / 64, ROUNDS * (chunk + 1) / 64);
        tokio::task::yield_now().await;
    }
    value
}

pub fn expected(sequence: u64) -> u64 {
    calculate(initial(sequence), 0, ROUNDS)
}

pub fn expected_checksum(count: u64) -> u64 {
    (0..count).fold(0_u64, |sum, sequence| sum.wrapping_add(expected(sequence)))
}

fn initial(sequence: u64) -> u64 {
    sequence.wrapping_add(0x9e37_79b9_7f4a_7c15)
}

fn calculate(mut value: u64, start: u64, end: u64) -> u64 {
    for round in start..end {
        value = value.rotate_left(13).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ round;
    }
    std::hint::black_box(value)
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn cooperative_chunks_preserve_the_complete_computation() {
        for sequence in [0, 1, 511] {
            assert_eq!(super::run(sequence).await, super::expected(sequence));
        }
    }
}
