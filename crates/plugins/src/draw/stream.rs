use crate::draw::DrawError;
use std::collections::HashMap;

/// 均匀 64 位随机数的来源：操作系统随机源，或由见证种子确定的 blake3 输出流。
pub(crate) trait Stream {
    fn next_u64(&mut self) -> Result<u64, DrawError>;
}

const OS_BATCH: usize = 32;

/// 每次向操作系统取 `OS_BATCH` 个数，洗一副牌只需要一两次系统调用。
pub(crate) struct OsStream {
    buffer: [u64; OS_BATCH],
    next: usize,
}

impl OsStream {
    pub(crate) fn new() -> Self {
        Self {
            buffer: [0; OS_BATCH],
            next: OS_BATCH,
        }
    }
}

impl Stream for OsStream {
    fn next_u64(&mut self) -> Result<u64, DrawError> {
        if self.next == OS_BATCH {
            let mut bytes = [0u8; OS_BATCH * 8];
            getrandom::fill(&mut bytes).map_err(|error| DrawError::Entropy(error.to_string()))?;
            for (slot, chunk) in self.buffer.iter_mut().zip(bytes.as_chunks::<8>().0) {
                *slot = u64::from_le_bytes(*chunk);
            }
            self.next = 0;
        }
        let value = self.buffer[self.next];
        self.next += 1;
        Ok(value)
    }
}

/// 见证用的确定性流：同一个种子在任何进程、任何版本都给出同一串数，公开种子后任何人都能复算结果。
pub(crate) struct SeedStream(blake3::OutputReader);

const STREAM_CONTEXT: &str = "kxed-plugin-draw 2026-11 draw stream";

impl SeedStream {
    pub(crate) fn new(seed: &[u8; 32]) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key(STREAM_CONTEXT);
        hasher.update(seed);
        Self(hasher.finalize_xof())
    }
}

impl Stream for SeedStream {
    fn next_u64(&mut self) -> Result<u64, DrawError> {
        let mut bytes = [0u8; 8];
        self.0.fill(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }
}

/// `[0, n)` 上的均匀整数。2^64 不是 n 的倍数时，直接取模会让小的余数多出现一次，所以丢掉落在最后不完整一段里的取值再重抽；`n == 1` 不消耗随机数，洗牌与抽取因此消耗同一串数。
pub(crate) fn below(stream: &mut impl Stream, n: u64) -> Result<u64, DrawError> {
    assert!(n > 0, "the range must not be empty");
    if n == 1 {
        return Ok(0);
    }
    let incomplete = (u64::MAX % n + 1) % n;
    loop {
        let value = stream.next_u64()?;
        if value <= u64::MAX - incomplete {
            return Ok(value % n);
        }
    }
}

/// 正向 Fisher-Yates：第 i 步把 `[i, len)` 中均匀选出的一项换到位置 i。
pub(crate) fn shuffle_in_place<T>(
    stream: &mut impl Stream,
    items: &mut [T],
) -> Result<(), DrawError> {
    let len = items.len();
    for index in 0..len {
        let offset = below(stream, (len - index) as u64)? as usize;
        items.swap(index, index + offset);
    }
    Ok(())
}

/// 与 [`shuffle_in_place`] 同一串交换的前 `wanted` 步，只记被换过的位置，内存随 `wanted` 而不是池子大小增长。
pub(crate) fn prefix<T: Clone>(
    stream: &mut impl Stream,
    pool: &[T],
    wanted: usize,
) -> Result<Vec<T>, DrawError> {
    let len = pool.len();
    if wanted > len {
        return Err(DrawError::PoolTooSmall { pool: len, wanted });
    }
    let mut moved: HashMap<usize, usize> = HashMap::with_capacity(wanted);
    let mut picked = Vec::with_capacity(wanted);
    for index in 0..wanted {
        let other = index + below(stream, (len - index) as u64)? as usize;
        let at_other = moved.get(&other).copied().unwrap_or(other);
        let at_index = moved.get(&index).copied().unwrap_or(index);
        moved.insert(other, at_index);
        picked.push(pool[at_other].clone());
    }
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::{below, prefix, shuffle_in_place, SeedStream, Stream};
    use crate::draw::DrawError;

    struct Scripted(Vec<u64>);

    impl Stream for Scripted {
        fn next_u64(&mut self) -> Result<u64, DrawError> {
            Ok(self.0.remove(0))
        }
    }

    /// n = 3 时 2^64 mod 3 = 1，只有 u64::MAX 落在不完整的一段，它被丢掉，下一次的 7 给出 1。
    #[test]
    fn values_in_the_incomplete_last_range_are_redrawn() {
        let mut stream = Scripted(vec![u64::MAX, 7]);
        assert_eq!(below(&mut stream, 3).unwrap(), 1);
        assert!(stream.0.is_empty());
        let mut kept = Scripted(vec![u64::MAX - 1]);
        assert_eq!(below(&mut kept, 3).unwrap(), (u64::MAX - 1) % 3);
        let mut power_of_two = Scripted(vec![u64::MAX]);
        assert_eq!(below(&mut power_of_two, 8).unwrap(), 7);
    }

    #[test]
    fn the_sparse_prefix_matches_the_in_place_shuffle() {
        let seed = [42u8; 32];
        let pool: Vec<u32> = (0..200).collect();
        let mut shuffled = pool.clone();
        shuffle_in_place(&mut SeedStream::new(&seed), &mut shuffled).unwrap();
        for wanted in [0, 1, 17, 199, 200] {
            let picked = prefix(&mut SeedStream::new(&seed), &pool, wanted).unwrap();
            assert_eq!(picked, shuffled[..wanted], "{wanted}");
        }
    }
}
