//! gate 的三个 smoke 默认用固定端口；`KXED_SMOKE_PORT_BASE` 把它们整体挪到另一段，同机并行跑两套 gate 或默认端口被占时使用。
//! 每个进程占连续 5 个端口（HTTP=base，TCP=+1，UDP=+2，cluster=+3，gossip=+4），各 smoke 的进程用不同的槽位，互不重叠。

use super::process;
use anyhow::{Context, Result, bail};

pub const BASE_VARIABLE: &str = "KXED_SMOKE_PORT_BASE";
const SPAN: u16 = 5;
/// default、livecell 两个、task 两个节点。
const SLOTS: u16 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmokePorts {
    pub http: u16,
    pub tcp: u16,
    pub udp: u16,
    pub cluster: u16,
    pub gossip: u16,
}

impl SmokePorts {
    pub const fn block(base: u16) -> Self {
        Self {
            http: base,
            tcp: base + 1,
            udp: base + 2,
            cluster: base + 3,
            gossip: base + 4,
        }
    }

    /// 设置了 base 时取第 `slot` 个 5 端口块，否则用该 smoke 的默认端口。
    pub fn resolve(slot: u16, default: Self) -> Result<Self> {
        Ok(
            match configured(std::env::var(BASE_VARIABLE).ok().as_deref())? {
                Some(base) => Self::block(base + slot * SPAN),
                None => default,
            },
        )
    }

    pub fn require_available(&self) -> Result<()> {
        process::require_ports_available(
            &[self.http, self.tcp, self.cluster],
            &[self.udp, self.gossip],
        )
    }

    /// full-backend 的业务 TCP 与 UDP 监听名为 `main`；没有注册业务监听的示例配置这两个键会启动失败。
    pub fn bind_env(&self, business_listeners: bool) -> Vec<(&'static str, String)> {
        let local = |port: u16| format!("127.0.0.1:{port}");
        let mut env = vec![
            ("KXED__SERVER__HTTP__BIND", local(self.http)),
            ("KXED__FABRIC__CLUSTER__BIND", local(self.cluster)),
            ("KXED__FABRIC__GOSSIP__BIND", local(self.gossip)),
        ];
        if business_listeners {
            env.extend([
                ("KXED__SERVER__TCP__LISTENERS__MAIN__BIND", local(self.tcp)),
                ("KXED__SERVER__UDP__LISTENERS__MAIN__BIND", local(self.udp)),
            ]);
        }
        env
    }
}

pub fn overridden() -> Result<bool> {
    Ok(configured(std::env::var(BASE_VARIABLE).ok().as_deref())?.is_some())
}

pub(crate) fn configured(value: Option<&str>) -> Result<Option<u16>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let base: u16 = value
        .trim()
        .parse()
        .with_context(|| format!("{BASE_VARIABLE} must be a port number, got {value:?}"))?;
    if base < 1024 || u32::from(base) + u32::from(SPAN * SLOTS) > 49_152 {
        bail!(
            "{BASE_VARIABLE}={base} must leave {} ports between 1024 and the ephemeral range starting at 49152",
            SPAN * SLOTS
        );
    }
    Ok(Some(base))
}

#[cfg(test)]
mod tests {
    use super::{SLOTS, SPAN, SmokePorts, configured};
    use std::collections::BTreeSet;

    #[test]
    fn a_block_follows_the_documented_offsets() {
        assert_eq!(
            SmokePorts::block(28080),
            SmokePorts {
                http: 28080,
                tcp: 28081,
                udp: 28082,
                cluster: 28083,
                gossip: 28084
            }
        );
    }

    #[test]
    fn every_slot_under_one_base_uses_distinct_ports() {
        let ports: Vec<u16> = (0..SLOTS)
            .map(|slot| SmokePorts::block(28080 + slot * SPAN))
            .flat_map(|ports| {
                [
                    ports.http,
                    ports.tcp,
                    ports.udp,
                    ports.cluster,
                    ports.gossip,
                ]
            })
            .collect();
        assert_eq!(ports.iter().collect::<BTreeSet<_>>().len(), ports.len());
    }

    #[test]
    fn the_base_must_be_a_port_outside_privileged_and_ephemeral_ranges() {
        assert_eq!(configured(None).unwrap(), None);
        assert_eq!(configured(Some("28080")).unwrap(), Some(28080));
        for invalid in ["80", "49140", "port", "-1", "70000"] {
            let error = configured(Some(invalid)).unwrap_err().to_string();
            assert!(error.contains("KXED_SMOKE_PORT_BASE"), "{invalid}: {error}");
        }
    }

    #[test]
    fn bind_variables_name_the_main_listeners_only_when_the_example_has_them() {
        let env = SmokePorts::block(28080).bind_env(true);
        assert!(env.contains(&(
            "KXED__SERVER__TCP__LISTENERS__MAIN__BIND",
            "127.0.0.1:28081".into()
        )));
        assert!(env.contains(&("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:28083".into())));
        let env = SmokePorts::block(28080).bind_env(false);
        assert_eq!(env.len(), 3);
        assert!(env.iter().all(|(key, _)| !key.contains("LISTENERS")));
    }
}
