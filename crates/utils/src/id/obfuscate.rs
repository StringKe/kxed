use super::{IdError, SnowflakeId};
use std::sync::OnceLock;

/// Feistel 混淆器允许的最小位宽（左右半区各至少 1 bit）。
pub const MIN_OBFUSCATOR_BITS: u8 = 2;
/// Feistel 混淆器默认位宽，匹配 63 位非负 [`SnowflakeId`]。
pub const DEFAULT_OBFUSCATOR_BITS: u8 = 63;
/// Feistel 混淆器允许的最大位宽（完整 `u64`）。
pub const MAX_OBFUSCATOR_BITS: u8 = 64;

/// 固定非零域分离默认种子，保证无配置构造也能得到确定性排列。
const DEFAULT_SEED: u64 = 0x6a09_e667_f3bc_c909;
const KEY_ABSORB_INIT: u64 = 0x9e37_79b9_7f4a_7c15;
const NAMESPACE_SALT: u64 = 0xd1b5_4a32_d192_ed03;
const ROUND_COUNT: usize = 6;

static DEFAULT_SNOWFLAKE_OBFUSCATOR: OnceLock<IdObfuscator> = OnceLock::new();

/// 基于 6 轮交替半宽 Feistel 与 SplitMix64 Mix13 的可逆整数混淆器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdObfuscator {
    bits: u8,
    seed: u64,
    round_keys: [u64; ROUND_COUNT],
}

impl Default for IdObfuscator {
    fn default() -> Self {
        Self::new()
    }
}

impl IdObfuscator {
    /// 使用固定非零默认种子创建 63 位混淆器。
    pub fn new() -> Self {
        Self::from_seed(DEFAULT_SEED)
    }

    /// 使用指定 `u64` 种子创建默认 63 位混淆器。
    pub fn from_seed(seed: u64) -> Self {
        let bits = DEFAULT_OBFUSCATOR_BITS;
        Self {
            bits,
            seed,
            round_keys: derive_round_keys(seed, bits),
        }
    }

    /// 通过小端序海绵吸收全部字节密钥，创建默认 63 位混淆器。
    pub fn from_key(key: &[u8]) -> Self {
        Self::from_seed(absorb_bytes(KEY_ABSORB_INIT, key))
    }

    /// 调整混淆位宽（`2..=64`）并按新位宽重算 6 轮密钥，隔离不同位宽排列。
    pub fn with_bits(mut self, bits: u8) -> Result<Self, IdError> {
        if !(MIN_OBFUSCATOR_BITS..=MAX_OBFUSCATOR_BITS).contains(&bits) {
            return Err(IdError::InvalidBitWidth {
                bits,
                min: MIN_OBFUSCATOR_BITS,
                max: MAX_OBFUSCATOR_BITS,
            });
        }
        self.bits = bits;
        self.round_keys = derive_round_keys(self.seed, bits);
        Ok(self)
    }

    /// 混入业务命名空间字节并重算轮密钥，使不同实体类型的编码互不碰撞。
    pub fn with_namespace(mut self, namespace: &str) -> Self {
        let mixed = splitmix64(self.seed ^ NAMESPACE_SALT);
        self.seed = absorb_bytes(mixed, namespace.as_bytes());
        self.round_keys = derive_round_keys(self.seed, self.bits);
        self
    }

    /// 返回当前混淆器位宽。
    pub const fn bits(&self) -> u8 {
        self.bits
    }

    /// 返回当前位宽下可混淆的最大无符号整数。
    pub const fn max_value(&self) -> u64 {
        if self.bits == MAX_OBFUSCATOR_BITS {
            u64::MAX
        } else {
            (1_u64 << self.bits) - 1
        }
    }

    /// 对给定范围 `0..=max_value()` 内的整数执行可逆混淆。
    pub fn obfuscate_u64(&self, value: u64) -> Result<u64, IdError> {
        let max = self.max_value();
        if value > max {
            return Err(IdError::ValueOutOfRange { value, max });
        }
        let (right_bits, left_mask, right_mask) = self.feistel_layout();
        let mut left = value >> right_bits;
        let mut right = value & right_mask;
        for (round, &round_key) in self.round_keys.iter().enumerate() {
            let mask = if round % 2 == 0 {
                left_mask
            } else {
                right_mask
            };
            let next_left = right;
            let next_right = left ^ (splitmix64(right ^ round_key) & mask);
            left = next_left;
            right = next_right;
        }
        Ok((left << right_bits) | right)
    }

    /// 精确还原经 [`Self::obfuscate_u64`] 混淆后的整数。
    pub fn deobfuscate_u64(&self, value: u64) -> Result<u64, IdError> {
        let max = self.max_value();
        if value > max {
            return Err(IdError::ValueOutOfRange { value, max });
        }
        let (right_bits, left_mask, right_mask) = self.feistel_layout();
        let mut left = value >> right_bits;
        let mut right = value & right_mask;
        for (round, &round_key) in self.round_keys.iter().enumerate().rev() {
            let mask = if round % 2 == 0 {
                left_mask
            } else {
                right_mask
            };
            let prev_right = left;
            let prev_left = right ^ (splitmix64(prev_right ^ round_key) & mask);
            left = prev_left;
            right = prev_right;
        }
        Ok((left << right_bits) | right)
    }

    /// 混淆 63 位 [`SnowflakeId`]，要求混淆器位宽至少为 63 以保持双射不丢位。
    pub fn obfuscate_snowflake(&self, id: SnowflakeId) -> Result<u64, IdError> {
        if self.bits < DEFAULT_OBFUSCATOR_BITS {
            return Err(IdError::InvalidBitWidth {
                bits: self.bits,
                min: DEFAULT_OBFUSCATOR_BITS,
                max: MAX_OBFUSCATOR_BITS,
            });
        }
        self.obfuscate_u64(id.as_u64())
    }

    /// 还原经 [`Self::obfuscate_snowflake`] 混淆后的数值为 [`SnowflakeId`]。
    pub fn deobfuscate_snowflake(&self, obfuscated: u64) -> Result<SnowflakeId, IdError> {
        if self.bits < DEFAULT_OBFUSCATOR_BITS {
            return Err(IdError::InvalidBitWidth {
                bits: self.bits,
                min: DEFAULT_OBFUSCATOR_BITS,
                max: MAX_OBFUSCATOR_BITS,
            });
        }
        let raw = self.deobfuscate_u64(obfuscated)?;
        let signed = i64::try_from(raw).map_err(|_| {
            IdError::InvalidSnowflakeId(format!(
                "deobfuscated value {raw} exceeds 63-bit snowflake range"
            ))
        })?;
        SnowflakeId::from_i64(signed)
    }

    const fn feistel_layout(&self) -> (u8, u64, u64) {
        let left_bits = self.bits / 2;
        let right_bits = self.bits - left_bits;
        let left_mask = (1_u64 << left_bits) - 1;
        let right_mask = (1_u64 << right_bits) - 1;
        (right_bits, left_mask, right_mask)
    }
}

/// 返回全局默认 [`SnowflakeId`] 混淆器，避免各编解码器重复派生轮密钥。
pub(crate) fn default_snowflake_obfuscator() -> &'static IdObfuscator {
    DEFAULT_SNOWFLAKE_OBFUSCATOR.get_or_init(IdObfuscator::new)
}

const fn splitmix64(input: u64) -> u64 {
    let mut state = input.wrapping_add(0x9e37_79b9_7f4a_7c15);
    state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    state ^ (state >> 31)
}

fn absorb_bytes(initial: u64, bytes: &[u8]) -> u64 {
    // 先吸收长度再分块吸收小端序字节，避免尾部零填充导致不同长度输入碰撞。
    let mut state = splitmix64(initial ^ (bytes.len() as u64));
    for chunk in bytes.chunks(8) {
        let mut block = [0_u8; 8];
        block[..chunk.len()].copy_from_slice(chunk);
        state = splitmix64(state ^ u64::from_le_bytes(block));
    }
    if state == 0 {
        DEFAULT_SEED
    } else {
        state
    }
}

fn derive_round_keys(seed: u64, bits: u8) -> [u64; ROUND_COUNT] {
    let mut state = splitmix64(seed ^ u64::from(bits).wrapping_mul(KEY_ABSORB_INIT));
    let mut keys = [0_u64; ROUND_COUNT];
    for key in &mut keys {
        state = splitmix64(state);
        *key = state;
    }
    keys
}
