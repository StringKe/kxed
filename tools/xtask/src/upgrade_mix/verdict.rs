//! 两个 revision 的 `HELLO_VERSION` 与 Task `ENVELOPE_FORMAT` 决定替换方式：任一不同都整批替换。
//! 真实进程上看到的握手结果必须与 Hello 版本一致：版本相同却互相拒绝，说明 wire 变了而没有抬升版本；版本不同却组成了集群，说明 Hello 没有挡住基线进程。

use anyhow::{Context, Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// 基线与 HEAD 进程互通，逐台替换。
    Rolling,
    /// 基线与 HEAD 进程按 Hello 版本互相拒绝，或读不懂对方的 Task 记录，整批替换。
    Batch,
}

/// 一个 revision 上决定基线与 HEAD 进程能否混跑的两个版本号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    pub hello: u8,
    pub envelope: u8,
}

pub fn expect(base: Versions, head: Versions) -> Plan {
    if base == head {
        Plan::Rolling
    } else {
        Plan::Batch
    }
}

/// 只看 Hello：先换上的一个 HEAD 进程应当加入集群（`Rolling`）还是被拒绝（`Batch`）。
pub fn handshake(base: Versions, head: Versions) -> Plan {
    if base.hello == head.hello {
        Plan::Rolling
    } else {
        Plan::Batch
    }
}

/// 从某个 revision 的源码读出 `pub const NAME: u8 = N;`；基线 revision 里的常量可以不带 `pub`。
pub fn parse_const(source: &str, name: &str) -> Result<u8> {
    let declaration = format!("const {name}: u8 =");
    let value = source
        .lines()
        .map(str::trim)
        .find_map(|line| {
            line.strip_prefix("pub ")
                .unwrap_or(line)
                .strip_prefix(declaration.as_str())
        })
        .with_context(|| format!("the source has no `pub const {name}: u8 = N;` line"))?;
    value
        .trim()
        .trim_end_matches(';')
        .trim()
        .parse()
        .with_context(|| format!("{name} {value:?} is not a u8"))
}

/// 换上第一个 HEAD 进程之后的一次观察。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observation {
    /// 每个进程都看到全部成员且 placement 不降级。
    pub joined: bool,
    pub head_ready: bool,
    /// HEAD 进程自己的 `kxed_fabric_hello_version_mismatch_total`。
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

/// `expected` 是 [`handshake`] 的结论。
pub fn confirm(expected: Plan, observed: Option<Plan>) -> Result<()> {
    match (expected, observed) {
        (expected, Some(observed)) if expected == observed => Ok(()),
        (Plan::Rolling, _) => bail!(
            "HELLO_VERSION is equal on both revisions, but the HEAD process did not join the base processes without a Hello mismatch: the wire changed without a HELLO_VERSION bump, or mixed membership is broken"
        ),
        (Plan::Batch, _) => bail!(
            "HELLO_VERSION differs between the revisions, but the HEAD process did not report the rejection (its kxed_fabric_hello_version_mismatch_total stayed 0 or its /readyz answered 200)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_are_read_from_the_constant_lines() {
        let source = "/// doc\npub const HELLO_VERSION: u8 = 14;\npub const OTHER: u8 = 1;\n";
        assert_eq!(parse_const(source, "HELLO_VERSION").unwrap(), 14);
        assert!(parse_const(source, "ENVELOPE_FORMAT").is_err());
        assert!(parse_const("pub const HELLO_VERSION: u8 = 300;", "HELLO_VERSION").is_err());
        let private = "    const ENVELOPE_FORMAT: u8 = 5;\n";
        assert_eq!(parse_const(private, "ENVELOPE_FORMAT").unwrap(), 5);
        let prefixed = "pub const MAX_ENVELOPE_FORMAT: u8 = 9;\n";
        assert!(parse_const(prefixed, "ENVELOPE_FORMAT").is_err());
    }

    #[test]
    fn any_differing_version_selects_a_batch_replacement() {
        let base = Versions {
            hello: 14,
            envelope: 5,
        };
        assert_eq!(expect(base, base), Plan::Rolling);
        assert_eq!(handshake(base, base), Plan::Rolling);
        let hello = Versions { hello: 15, ..base };
        assert_eq!(expect(base, hello), Plan::Batch);
        assert_eq!(handshake(base, hello), Plan::Batch);
        let envelope = Versions {
            envelope: 6,
            ..base
        };
        assert_eq!(expect(base, envelope), Plan::Batch);
        assert_eq!(handshake(base, envelope), Plan::Rolling);
        let both = Versions {
            hello: 15,
            envelope: 6,
        };
        assert_eq!(expect(base, both), Plan::Batch);
        assert_eq!(handshake(base, both), Plan::Batch);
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
        assert!(
            silent_break
                .to_string()
                .contains("without a HELLO_VERSION bump")
        );
        let unchecked = confirm(Plan::Batch, None).unwrap_err();
        assert!(unchecked.to_string().contains("did not report"));
    }
}
