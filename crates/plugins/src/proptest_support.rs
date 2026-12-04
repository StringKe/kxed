//! 确定性伪随机属性测试生成器：供 `Cargo.lock` 未锁入 `proptest` 的 crate 使用。

/// 基于 SplitMix64 的确定性 PRNG，失败时输出种子以便稳定复现。
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct Rng {
    state: u64,
}

#[allow(dead_code)]
impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub(crate) fn usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }

    pub(crate) fn range(&mut self, low: usize, high_inclusive: usize) -> usize {
        low + self.usize(high_inclusive - low + 1)
    }

    pub(crate) fn bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    pub(crate) fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize(items.len())]
    }

    pub(crate) fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.range(0, max_len);
        (0..len).map(|_| self.next_u64() as u8).collect()
    }

    pub(crate) fn string_from(
        &mut self,
        alphabet: &[char],
        min_len: usize,
        max_len: usize,
    ) -> String {
        let len = self.range(min_len, max_len);
        (0..len).map(|_| *self.choose(alphabet)).collect()
    }

    pub(crate) fn ident(&mut self, min_len: usize, max_len: usize) -> String {
        const ALPHA: &[char] = &[
            'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'm', 'n', 'p', 'q', 'r', 's',
            't', 'u', 'v', 'w', 'x', 'y', 'z', '0', '1', '2', '3', '4', '5', '_', '-',
        ];
        let mut out = self.string_from(ALPHA, min_len.max(1), max_len.max(1));
        if !out.as_bytes()[0].is_ascii_lowercase() {
            out.replace_range(0..1, "a");
        }
        out
    }
}

/// 用确定性种子序列运行 `cases` 次属性测试，失败时在 panic 信息里附带种子编号。
#[allow(dead_code)]
pub(crate) fn run_cases(cases: u64, base_seed: u64, mut f: impl FnMut(&mut Rng, u64)) {
    for case in 0..cases {
        let seed = base_seed.wrapping_add(case.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng::new(seed);
        f(&mut rng, seed);
    }
}
