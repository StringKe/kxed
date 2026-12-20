use kxed_utils::net::CidrSet;
use std::net::IpAddr;

/// 解析后的来源 IP / CIDR 白名单，供独立 Mesh 私网监听器在 TCP 接入层直连校验。
#[derive(Clone, Debug, Default)]
pub(crate) struct IpAllowlist {
    set: CidrSet,
}

impl IpAllowlist {
    /// 解析 IP 与 IPv4/IPv6 CIDR 字符串列表。
    pub(crate) fn parse(entries: &[String]) -> Result<Self, String> {
        for (idx, raw) in entries.iter().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(format!("allow_ips[{idx}] must not be empty"));
            }
            if kxed_utils::net::parse_cidr_or_ip(trimmed).is_err() {
                return Err(format!(
                    "allow_ips[{idx}] (`{trimmed}`) is not a valid IP or CIDR"
                ));
            }
        }
        let set = CidrSet::parse(entries).map_err(|err| err.to_string())?;
        Ok(Self { set })
    }

    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    /// 校验来源 IP 是否在白名单内；对 IPv4-mapped IPv6（如 `::ffff:10.61.5.21`）先规整为规范形式。
    pub(crate) fn allows(&self, ip: IpAddr) -> bool {
        self.set.is_empty() || self.set.contains(ip.to_canonical())
    }
}
