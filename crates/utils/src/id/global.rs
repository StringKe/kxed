use super::generator::{SnowflakeConfig, SnowflakeGenerator};
use super::snowflake::{SnowflakeId, MAX_NODE_ID};
use super::IdError;
use std::sync::OnceLock;

static GLOBAL_GENERATOR: OnceLock<SnowflakeGenerator> = OnceLock::new();

/// 在进程启动早期显式初始化全局默认生成器的节点编号（`0..=1023`）；未显式调用时按主机名与 PID 确定性哈希自动推导。
/// 已初始化为相同节点编号时幂等返回 `Ok(())`，不同编号返回 [`IdError::NodeIdAlreadyInitialized`]。
pub fn init_node_id(node_id: u16) -> Result<(), IdError> {
    let config = SnowflakeConfig::new(node_id)?;
    let generator = SnowflakeGenerator::new(config)?;
    match GLOBAL_GENERATOR.set(generator) {
        Ok(()) => Ok(()),
        Err(_) => {
            let existing = global_generator().node_id();
            if existing == node_id {
                Ok(())
            } else {
                Err(IdError::NodeIdAlreadyInitialized {
                    existing,
                    requested: node_id,
                })
            }
        }
    }
}

/// 获取全局默认 [`SnowflakeGenerator`] 引用（首次访问时自动按主机名 + PID 确定性推导节点编号）。
pub fn global_generator() -> &'static SnowflakeGenerator {
    GLOBAL_GENERATOR.get_or_init(|| {
        let node_id = derive_default_node_id();
        SnowflakeGenerator::new(
            SnowflakeConfig::new(node_id).expect("derived node_id is always within 0..=1023"),
        )
        .expect("default snowflake config is always valid")
    })
}

/// 使用全局默认生成器分配下一个 64 位时间有序 [`SnowflakeId`]。
pub fn next_id() -> SnowflakeId {
    global_generator().next_id()
}

/// 使用全局默认生成器分配下一个 `i64` 数值 ID。
pub fn next_id_i64() -> i64 {
    next_id().as_i64()
}

fn derive_default_node_id() -> u16 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_owned()))
        .unwrap_or_else(|_| "kxed-local".to_owned());
    for byte in host.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in std::process::id().to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    ((hash ^ (hash >> 32)) as u16) & MAX_NODE_ID
}
