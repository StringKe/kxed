use super::IdError;
use super::generator::{SnowflakeConfig, SnowflakeGenerator};
use super::snowflake::{MAX_NODE_ID, SnowflakeId};
use std::sync::OnceLock;

static GLOBAL_GENERATOR: OnceLock<SnowflakeGenerator> = OnceLock::new();

/// 部署平台为每个作业注入的节点编号基址环境变量（`0..=1023`）：设置后节点编号取基址加实例偏移。
pub const NODE_ID_BASE_ENV: &str = "KXED_SNOWFLAKE_NODE_ID_BASE";
/// 部署平台为每个实例注入的节点编号偏移环境变量（`0..=1023`，缺省 `0`）：同一作业的并行实例按序号错开。
pub const NODE_ID_OFFSET_ENV: &str = "KXED_SNOWFLAKE_NODE_ID_OFFSET";

/// 在进程启动早期显式初始化全局默认生成器的节点编号（`0..=1023`）；未显式调用时优先按部署平台注入的
/// `KXED_SNOWFLAKE_NODE_ID_BASE` 与 `KXED_SNOWFLAKE_NODE_ID_OFFSET` 计算，未配置时按主机名与 PID 确定性哈希推导。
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
    if let Some(node_id) = env_node_id() {
        return node_id;
    }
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

/// 读取部署平台注入的节点编号基址与实例偏移；基址未配置或为空白时返回 `None`，走主机名与 PID 推导。
/// 基址或偏移非法、相加越界时直接 panic，让配置错误在首个 ID 生成处暴露。
fn env_node_id() -> Option<u16> {
    let base = std::env::var(NODE_ID_BASE_ENV).ok()?;
    if base.trim().is_empty() {
        return None;
    }
    let offset = std::env::var(NODE_ID_OFFSET_ENV).unwrap_or_default();
    Some(resolve_env_node_id(&base, &offset).unwrap_or_else(|message| panic!("{message}")))
}

fn resolve_env_node_id(base: &str, offset: &str) -> Result<u16, String> {
    let base: u16 = base.trim().parse().map_err(|_| {
        format!("{NODE_ID_BASE_ENV} 必须是 0..={MAX_NODE_ID} 的整数，实际为 {base:?}")
    })?;
    if base > MAX_NODE_ID {
        return Err(format!(
            "{NODE_ID_BASE_ENV} 必须是 0..={MAX_NODE_ID} 的整数，实际为 {base}"
        ));
    }
    let offset_text = offset.trim();
    let offset: u16 = if offset_text.is_empty() {
        0
    } else {
        offset_text.parse().map_err(|_| {
            format!("{NODE_ID_OFFSET_ENV} 必须是 0..={MAX_NODE_ID} 的整数，实际为 {offset:?}")
        })?
    };
    base.checked_add(offset)
        .filter(|node_id| *node_id <= MAX_NODE_ID)
        .ok_or_else(|| {
            format!(
                "{NODE_ID_BASE_ENV}={base} 加 {NODE_ID_OFFSET_ENV}={offset} 超过节点编号上限 {MAX_NODE_ID}"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_env_node_id_adds_offset_to_base() {
        assert_eq!(resolve_env_node_id("16", "0"), Ok(16));
        assert_eq!(resolve_env_node_id("16", "1"), Ok(17));
        assert_eq!(resolve_env_node_id(" 16 ", " 1 "), Ok(17));
        assert_eq!(resolve_env_node_id("16", ""), Ok(16));
        assert_eq!(resolve_env_node_id("0", "1023"), Ok(1023));
    }

    #[test]
    fn resolve_env_node_id_rejects_invalid_or_out_of_range_values() {
        for (base, offset) in [
            ("1024", "0"),
            ("1000", "24"),
            ("abc", "0"),
            ("-1", "0"),
            ("16", "abc"),
            ("16", "-1"),
            ("16", "1024"),
        ] {
            assert!(
                resolve_env_node_id(base, offset).is_err(),
                "base={base:?} offset={offset:?} 应被拒绝"
            );
        }
    }
}
