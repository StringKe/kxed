//! 两个 revision 的 `HELLO_VERSION` 决定替换方式，真实进程上看到的握手结果必须与它一致：
//! 版本相同却互相拒绝，说明 wire 变了而没有抬升版本；版本不同却组成了集群，说明 Hello 没有挡住旧进程。

use anyhow::{bail, Context, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// 新旧进程互通，逐台替换。
    Rolling,
    /// 新进程被旧进程按 Hello 版本拒绝，整批替换。
    Batch,
}

pub fn expect(base: u8, head: u8) -> Plan {
    if base == head {
        Plan::Rolling
    } else {
        Plan::Batch
    }
}

/// 从某个 revision 的 `crates/fabric/src/session/mod.rs` 读出 `pub const HELLO_VERSION: u8 = N;`。
pub fn parse_hello(source: &str) -> Result<u8> {
    let value = source
        .lines()
        .find_map(|line| line.trim().strip_prefix("pub const HELLO_VERSION: u8 ="))
        .context("the source has no `pub const HELLO_VERSION: u8 = N;` line")?;
    value
        .trim()
        .trim_end_matches(';')
        .trim()
        .parse()
        .with_context(|| format!("HELLO_VERSION {value:?} is not a u8"))
}

/// 换上第一个 HEAD 进程之后的一次观察。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observation {
    /// 每个进程都看到全部成员且 placement 不降级。
    pub joined: bool,
    pub head_ready: bool,
    /// 其余进程的 `kxed_fabric_hello_version_mismatch_total` 合计。
    pub mismatches: u64,
}

/// 还看不出结论时返回 `None`，调用方在期限内继续观察。
pub fn observed(observation: Observation) -> Option<Plan> {
    if observation.mismatches > 0 && !observation.head_ready {
        Some(Plan::Batch)
    } else if observation.mismatches == 0 && observation.joined && observation.head_ready {
        Some(Plan::Rolling)
    } else {
        None
    }
}

pub fn confirm(expected: Plan, observed: Option<Plan>) -> Result<()> {
    match (expected, observed) {
        (expected, Some(observed)) if expected == observed => Ok(()),
        (Plan::Rolling, _) => bail!(
            "HELLO_VERSION is equal on both revisions, but the HEAD process did not join the base processes without a Hello mismatch: the wire changed without a HELLO_VERSION bump, or mixed membership is broken"
        ),
        (Plan::Batch, _) => bail!(
            "HELLO_VERSION differs between the revisions, but the base processes did not reject the HEAD process (kxed_fabric_hello_version_mismatch_total stayed 0 or the HEAD /readyz answered 200)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hello_version_is_read_from_the_constant_line() {
        let source = "/// doc\npub const HELLO_VERSION: u8 = 14;\npub const OTHER: u8 = 1;\n";
        assert_eq!(parse_hello(source).unwrap(), 14);
        assert!(parse_hello("const HELLO_VERSION: u8 = 14;").is_err());
        assert!(parse_hello("pub const HELLO_VERSION: u8 = 300;").is_err());
        assert_eq!(expect(14, 14), Plan::Rolling);
        assert_eq!(expect(13, 14), Plan::Batch);
    }

    #[test]
    fn observations_decide_only_when_unambiguous() {
        let joined = Observation {
            joined: true,
            head_ready: true,
            mismatches: 0,
        };
        assert_eq!(observed(joined), Some(Plan::Rolling));
        let rejected = Observation {
            joined: false,
            head_ready: false,
            mismatches: 2,
        };
        assert_eq!(observed(rejected), Some(Plan::Batch));
        let starting = Observation::default();
        assert_eq!(observed(starting), None);
        let ready_despite_mismatch = Observation {
            head_ready: true,
            mismatches: 1,
            ..joined
        };
        assert_eq!(observed(ready_despite_mismatch), None);
    }

    #[test]
    fn the_observation_must_match_the_hello_versions() {
        confirm(Plan::Rolling, Some(Plan::Rolling)).unwrap();
        confirm(Plan::Batch, Some(Plan::Batch)).unwrap();
        let silent_break = confirm(Plan::Rolling, Some(Plan::Batch)).unwrap_err();
        assert!(silent_break
            .to_string()
            .contains("without a HELLO_VERSION bump"));
        let unchecked = confirm(Plan::Batch, None).unwrap_err();
        assert!(unchecked.to_string().contains("did not reject"));
    }
}
