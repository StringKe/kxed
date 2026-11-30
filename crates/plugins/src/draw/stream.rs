use crate::draw::DrawError;
use std::collections::HashMap;

/// 可插拔的密码学随机字节来源；默认实现为 [`OsEntropy`]，上层可接入硬件 RNG 或确定性测试桩。
pub trait EntropySource {
    fn fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), DrawError>;
}

impl<S: EntropySource + ?Sized> EntropySource for &mut S {
    fn fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), DrawError> {
        (**self).fill_bytes(dest)
    }
}

/// 基于操作系统密码学随机源（`getrandom`）的默认熵源，故障时返回 [`DrawError::Entropy`]。
#[derive(Clone, Copy, Debug, Default)]
pub struct OsEntropy;

impl EntropySource for OsEntropy {
    fn fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), DrawError> {
        getrandom::fill(dest).map_err(|error| DrawError::Entropy(error.to_string()))
    }
}

/// 均匀 64 位随机数的来源：外部熵源，或由见证种子确定的 blake3 输出流。
pub(crate) trait Stream {
    fn next_u64(&mut self) -> Result<u64, DrawError>;
}

const ENTROPY_BATCH: usize = 32;

/// 每次向熵源批量取 `ENTROPY_BATCH` 个数，洗一副牌只需要一两次调用。
pub(crate) struct EntropyStream<'a, S: EntropySource + ?Sized> {
    source: &'a mut S,
    buffer: [u64; ENTROPY_BATCH],
    next: usize,
}

impl<'a, S: EntropySource + ?Sized> EntropyStream<'a, S> {
    pub(crate) fn new(source: &'a mut S) -> Self {
        Self {
            source,
            buffer: [0; ENTROPY_BATCH],
            next: ENTROPY_BATCH,
        }
    }
}

impl<S: EntropySource + ?Sized> Stream for EntropyStream<'_, S> {
    fn next_u64(&mut self) -> Result<u64, DrawError> {
        if self.next == ENTROPY_BATCH {
            let mut bytes = [0u8; ENTROPY_BATCH * 8];
            self.source.fill_bytes(&mut bytes)?;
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
    use super::{below, prefix, shuffle_in_place, EntropySource, OsEntropy, SeedStream, Stream};
    use crate::draw::{
        draw_bytes_with, pick_without_replacement_with, shuffle_with, Commitment, DrawError, Seed,
    };

    struct Scripted(Vec<u64>);

    impl Stream for Scripted {
        fn next_u64(&mut self) -> Result<u64, DrawError> {
            Ok(self.0.remove(0))
        }
    }

    struct CounterEntropy(u8);

    impl EntropySource for CounterEntropy {
        fn fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), DrawError> {
            for byte in dest {
                *byte = self.0;
                self.0 = self.0.wrapping_add(1);
            }
            Ok(())
        }
    }

    struct FailingEntropy(&'static str);

    impl EntropySource for FailingEntropy {
        fn fill_bytes(&mut self, _dest: &mut [u8]) -> Result<(), DrawError> {
            Err(DrawError::Entropy(self.0.to_owned()))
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

    #[test]
    fn custom_entropy_drives_shuffle_pick_seed_and_bytes_deterministically() {
        let pool: Vec<u8> = (0..20).collect();
        let mut first = pool.clone();
        let mut second = pool.clone();
        shuffle_with(&mut first, &mut CounterEntropy(1)).unwrap();
        shuffle_with(&mut second, &mut CounterEntropy(1)).unwrap();
        assert_eq!(first, second);
        let picked = pick_without_replacement_with(&pool, 6, &mut CounterEntropy(1)).unwrap();
        assert_eq!(picked, first[..6]);

        let seed = Seed::from_entropy(&mut CounterEntropy(10)).unwrap();
        let expected: [u8; 32] = std::array::from_fn(|index| 10u8.wrapping_add(index as u8));
        assert_eq!(seed, Seed::from_bytes(expected));
        let (commitment, reveal) = Commitment::new(seed);
        let hand = reveal.pick_without_replacement(&pool, 4).unwrap();
        commitment.verify(&reveal, &pool, &hand).unwrap();

        let mut source: Box<dyn EntropySource> = Box::new(CounterEntropy(5));
        let raw = draw_bytes_with(4, source.as_mut()).unwrap();
        assert_eq!(raw, vec![5, 6, 7, 8]);
    }

    #[test]
    fn failing_entropy_source_fails_closed_across_all_entry_points() {
        let mut items = [1u8, 2, 3, 4];
        let mut broken = FailingEntropy("hardware rng offline");
        assert_eq!(
            shuffle_with(&mut items, &mut broken).unwrap_err(),
            DrawError::Entropy("hardware rng offline".to_owned())
        );
        assert_eq!(items, [1, 2, 3, 4]);
        assert_eq!(
            pick_without_replacement_with(&items, 2, &mut broken).unwrap_err(),
            DrawError::Entropy("hardware rng offline".to_owned())
        );
        assert_eq!(
            Seed::from_entropy(&mut broken).unwrap_err(),
            DrawError::Entropy("hardware rng offline".to_owned())
        );
        assert_eq!(
            draw_bytes_with(16, &mut broken).unwrap_err(),
            DrawError::Entropy("hardware rng offline".to_owned())
        );
    }

    #[test]
    fn os_entropy_matches_default_entry_point_contracts() {
        let mut deck: Vec<u8> = (0..52).collect();
        shuffle_with(&mut deck, &mut OsEntropy).unwrap();
        let mut sorted = deck.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..52).collect::<Vec<_>>());

        let picked = pick_without_replacement_with(&deck, 5, &mut OsEntropy).unwrap();
        assert_eq!(picked.len(), 5);
        let seed = Seed::from_entropy(&mut OsEntropy).unwrap();
        let (commitment, reveal) = Commitment::new(seed);
        let hand = reveal.pick_without_replacement(&deck, 3).unwrap();
        commitment.verify(&reveal, &deck, &hand).unwrap();

        let bytes = draw_bytes_with(32, &mut OsEntropy).unwrap();
        assert_eq!(bytes.len(), 32);
    }
}
