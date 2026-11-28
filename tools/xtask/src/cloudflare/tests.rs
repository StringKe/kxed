use super::build::{entries, is_amd64_elf, OVERLAY};
use super::smoke::Targets;
use super::{parse, Command, CONTAINERS};
use std::path::Path;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn subcommands_parse_and_extra_arguments_are_rejected() {
    assert_eq!(parse(&strings(&["build"])).unwrap(), Command::Build);
    assert_eq!(parse(&strings(&["deploy"])).unwrap(), Command::Deploy);
    assert!(parse(&strings(&["build", "--fast"])).is_err());
    assert!(parse(&strings(&["smoke"])).is_err());
    assert!(parse(&strings(&[])).is_err());
    assert!(
        parse(&strings(&["smoke", "kxed.dev"])).is_err(),
        "a base without a scheme is rejected"
    );
}

#[test]
fn a_public_domain_derives_every_demo_and_loopback_checks_only_the_site() {
    let public = Targets::parse("https://kxed.dev/", &[]).unwrap();
    assert_eq!(
        public.sites,
        [
            ("site", "https://kxed.dev".to_owned()),
            ("admin", "https://admin.kxed.dev".to_owned()),
            ("foundation", "https://foundation.kxed.dev".to_owned()),
            ("tenant", "https://tenant.kxed.dev".to_owned()),
        ]
    );
    let local = Targets::parse(
        "http://127.0.0.1:18084",
        &strings(&["tenant=http://127.0.0.1:8080/"]),
    )
    .unwrap();
    assert_eq!(
        local.sites,
        [
            ("site", "http://127.0.0.1:18084".to_owned()),
            ("tenant", "http://127.0.0.1:8080".to_owned()),
        ]
    );
    assert!(Targets::parse("http://127.0.0.1:1", &strings(&["shop=http://x"])).is_err());
    assert!(Targets::parse("http://127.0.0.1:1", &strings(&["tenant"])).is_err());
}

/// 每个上下文都有 Dockerfile、二进制与带部署 overlay 的配置；只有官网带文档，上游副本不进镜像。
#[test]
fn every_context_carries_its_binary_config_and_overlay_and_only_the_site_carries_docs() {
    let root = crate::support::workspace_root();
    let markdown = strings(&[
        "README.md",
        "docs/guide/01-start.md",
        "third_party/fred/README.md",
    ]);
    for container in CONTAINERS {
        if !root
            .join("examples")
            .join(container.example)
            .join("config")
            .is_dir()
        {
            continue;
        }
        let binary = Path::new("/bin").join(container.binary());
        let listed = entries(&root, &binary, container, &markdown).unwrap();
        let paths: Vec<&str> = listed.iter().map(|entry| entry.path.as_str()).collect();
        assert!(paths.contains(&"Dockerfile"), "{paths:?}");
        assert!(
            paths.contains(&format!("bin/{}", container.binary()).as_str()),
            "{paths:?}"
        );
        for (name, _) in OVERLAY {
            assert!(
                paths.contains(&format!("config/environments/production/{name}").as_str()),
                "{paths:?}"
            );
        }
        let docs: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|path| path.starts_with("docs/"))
            .collect();
        if container.name == "site" {
            assert_eq!(docs, ["docs/README.md", "docs/docs/guide/01-start.md"]);
        } else {
            assert!(docs.is_empty(), "{docs:?}");
        }
        let dockerfile = listed[0].source.as_ref().unwrap();
        assert!(dockerfile.is_file(), "{} is missing", dockerfile.display());
    }
}

#[test]
fn only_a_little_endian_x86_64_elf_counts_as_amd64() {
    let mut header = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
    header.resize(18, 0);
    let amd64 = [header.clone(), vec![62, 0]].concat();
    let arm64 = [header, vec![183, 0]].concat();
    assert!(is_amd64_elf(&amd64));
    assert!(!is_amd64_elf(&arm64));
    assert!(!is_amd64_elf(b"\xcf\xfa\xed\xfe"));
}
