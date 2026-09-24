use std::net::Ipv4Addr;
use std::path::PathBuf;

pub(super) struct Volume {
    pub source: String,
    pub target: PathBuf,
    pub read_only: bool,
}

pub(super) fn number(name: &str, value: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("{name} must be a non-negative integer, got {value:?}"))
}

pub(super) fn positive(value: usize) -> Result<usize, String> {
    (value > 0)
        .then_some(value)
        .ok_or_else(|| "KXED_BENCH_DOCKER_CPUS_PER_NODE must be at least 1".into())
}

pub(super) fn memory(value: String) -> Result<String, String> {
    let digits = value.trim_end_matches(['b', 'k', 'm', 'g']);
    let valid = !digits.is_empty()
        && digits.len() + 1 >= value.len()
        && digits.bytes().all(|byte| byte.is_ascii_digit());
    valid
        .then_some(value)
        .ok_or_else(|| "KXED_BENCH_DOCKER_MEMORY must look like 512m or 2g".into())
}

pub(super) fn parse_subnet(value: &str) -> Result<(u32, u8), String> {
    let invalid = || {
        format!("KXED_BENCH_DOCKER_SUBNET must be an IPv4 CIDR with prefix 8..=28, got {value:?}")
    };
    let (address, prefix) = value.split_once('/').ok_or_else(invalid)?;
    let address: Ipv4Addr = address.parse().map_err(|_| invalid())?;
    let prefix: u8 = prefix.parse().map_err(|_| invalid())?;
    if !(8..=28).contains(&prefix) {
        return Err(invalid());
    }
    let mask = u32::MAX << (32 - prefix);
    Ok((u32::from(address) & mask, prefix))
}

pub(super) fn parse_volumes(value: &str) -> Result<Vec<Volume>, String> {
    value
        .split(',')
        .map(|entry| {
            let invalid = || {
                format!("KXED_BENCH_DOCKER_VOLUMES entry {entry:?} must be volume:/path or volume:/path:ro")
            };
            let mut parts = entry.split(':');
            let (Some(source), Some(target)) = (parts.next(), parts.next()) else {
                return Err(invalid());
            };
            let read_only = match (parts.next(), parts.next()) {
                (None, None) | (Some("rw"), None) => false,
                (Some("ro"), None) => true,
                _ => return Err(invalid()),
            };
            let target = PathBuf::from(target);
            if source.is_empty() || !target.is_absolute() {
                return Err(invalid());
            }
            Ok(Volume {
                source: source.to_owned(),
                target,
                read_only,
            })
        })
        .collect()
}

/// 控制器看到的是 VM 的全部在线 vCPU，据此在启动前拒绝越界 cpuset。
pub(super) fn online_cpus() -> Option<usize> {
    let text = std::fs::read_to_string("/sys/devices/system/cpu/online").ok()?;
    let last = text
        .trim()
        .split([',', '-'])
        .filter_map(|value| value.parse::<usize>().ok())
        .max()?;
    Some(last + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subnets_volumes_and_memory_are_validated_strictly() {
        assert_eq!(
            parse_subnet("172.29.77.9/24"),
            Ok((u32::from(Ipv4Addr::new(172, 29, 77, 0)), 24))
        );
        assert!(parse_subnet("172.29.77.0").is_err() && parse_subnet("172.29.77.0/31").is_err());
        let volumes =
            parse_volumes("kxed-linux-target:/target:ro,kxed-bench-shared:/shared").unwrap();
        assert!(volumes[0].read_only && !volumes[1].read_only);
        assert!(parse_volumes("relative:target").is_err() && parse_volumes("a:/b:rx").is_err());
        assert!(
            memory("512m".into()).is_ok()
                && memory("2gb".into()).is_err()
                && memory("m".into()).is_err()
        );
    }
}
