//! 属性测试：覆盖 Mesh `IpAllowlist` 的 IPv4/IPv6/IPv4-mapped 规整与 `MeshConfig.path` 规范化校验（对应 fix 3f64ae204）。

use crate::mesh::config::MeshConfig;
use crate::mesh::guard::IpAllowlist;
use crate::proptest_support::{run_cases, Rng};
use kxed_core::{ConfigSection, SecretString};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn random_v4(rng: &mut Rng) -> Ipv4Addr {
    Ipv4Addr::from((rng.next_u64() & 0xffff_ffff) as u32)
}

fn random_v6_non_mapped(rng: &mut Rng) -> Ipv6Addr {
    let hi = (rng.next_u64() & 0x0fff_ffff_ffff_ffff) | 0x2000_0000_0000_0000;
    let lo = rng.next_u64();
    Ipv6Addr::from(((hi as u128) << 64) | (lo as u128))
}

#[test]
fn proptest_ip_allowlist_canonicalizes_bare_ipv4_and_mapped_ipv6() {
    run_cases(128, 0x3f64_ae20_0101, |rng, seed| {
        let allowed = random_v4(rng);
        let query = if rng.bool() { allowed } else { random_v4(rng) };

        let list_v4 = IpAllowlist::parse(&[format!("  {allowed}  ")]).expect("valid v4");
        let list_mapped =
            IpAllowlist::parse(&[allowed.to_ipv6_mapped().to_string()]).expect("valid mapped v6");

        let expected = allowed == query;
        assert_eq!(
            list_v4.allows(IpAddr::V4(query)),
            expected,
            "seed={seed}: v4 list vs v4 query"
        );
        assert_eq!(
            list_v4.allows(IpAddr::V6(query.to_ipv6_mapped())),
            expected,
            "seed={seed}: v4 list vs mapped query"
        );
        assert_eq!(
            list_mapped.allows(IpAddr::V4(query)),
            expected,
            "seed={seed}: mapped list vs v4 query"
        );
        assert_eq!(
            list_mapped.allows(IpAddr::V6(query.to_ipv6_mapped())),
            expected,
            "seed={seed}: mapped list vs mapped query"
        );

        let pure_v6 = random_v6_non_mapped(rng);
        assert!(
            !list_v4.allows(IpAddr::V6(pure_v6)) && !list_mapped.allows(IpAddr::V6(pure_v6)),
            "seed={seed}: non-mapped v6 must not match v4 allowlist"
        );
    });
}

#[test]
fn proptest_ip_allowlist_canonicalizes_ipv4_mapped_cidr() {
    run_cases(128, 0x3f64_ae20_0102, |rng, seed| {
        let net_ip = random_v4(rng);
        let prefix = rng.range(0, 32) as u8;
        let query = random_v4(rng);

        let list_v4 = IpAllowlist::parse(&[format!("{net_ip}/{prefix}")]).expect("v4 cidr");
        let list_mapped =
            IpAllowlist::parse(&[format!("::ffff:{net_ip}/{}", prefix + 96)]).expect("mapped cidr");

        let mask = if prefix == 0 {
            0u32
        } else {
            u32::MAX << (32 - prefix)
        };
        let expected = (u32::from(net_ip) & mask) == (u32::from(query) & mask);

        assert_eq!(
            list_v4.allows(IpAddr::V4(query)),
            expected,
            "seed={seed}: v4 cidr vs v4 query"
        );
        assert_eq!(
            list_v4.allows(IpAddr::V6(query.to_ipv6_mapped())),
            expected,
            "seed={seed}: v4 cidr vs mapped query"
        );
        assert_eq!(
            list_mapped.allows(IpAddr::V4(query)),
            expected,
            "seed={seed}: mapped cidr vs v4 query"
        );
        assert_eq!(
            list_mapped.allows(IpAddr::V6(query.to_ipv6_mapped())),
            expected,
            "seed={seed}: mapped cidr vs mapped query"
        );
    });
}

#[test]
fn proptest_mesh_config_path_validation() {
    const PSK: &str = "0123456789abcdef0123456789abcdef";
    run_cases(96, 0x3f64_ae20_0103, |rng, seed| {
        let segs = rng.range(1, 4);
        let mut valid_path = String::new();
        for _ in 0..segs {
            valid_path.push('/');
            valid_path.push_str(&rng.ident(2, 8));
        }
        let mut cfg = MeshConfig {
            enabled: true,
            bind: Some("127.0.0.1:0".to_owned()),
            psk: Some(SecretString::from(PSK.to_owned())),
            path: valid_path.clone(),
            ..MeshConfig::default()
        };
        assert!(
            cfg.validate().is_ok(),
            "seed={seed}: canonical non-root path `{valid_path}` must validate"
        );

        for bad in [
            "/".to_owned(),
            valid_path[1..].to_owned(),
            format!("{valid_path}/"),
            format!("{valid_path}/../x"),
            format!("{valid_path}/%2f"),
        ] {
            cfg.path = bad.clone();
            assert!(
                cfg.validate().is_err(),
                "seed={seed}: invalid mesh.path `{bad}` must fail"
            );
        }
    });
}
