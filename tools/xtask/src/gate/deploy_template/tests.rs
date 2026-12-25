use super::build_args;
use super::container::run_args;
use super::variant::{SECURITY_PREFLIGHT, VARIANTS, rejection, with_preflight};
use crate::support;
use std::path::Path;

const DOCKERFILE: &str = "# syntax=docker/dockerfile:1\nFROM rust:1.98.1-bookworm AS builder\nRUN true\n\nFROM debian:bookworm-slim\n";

#[test]
fn a_registry_mirror_replaces_the_frontend_and_every_base_image_without_editing_the_template() {
    let mirror = Some("mirror.example/hub");
    let args = build_args(DOCKERFILE, "abc", mirror, Path::new("/tmp/app")).join(" ");
    for expected in [
        "--build-arg KXED_REVISION=abc",
        "--build-arg BUILDKIT_SYNTAX=mirror.example/hub/docker/dockerfile:1",
        "--build-context rust:1.98.1-bookworm=docker-image://mirror.example/hub/library/rust:1.98.1-bookworm",
        "--build-context debian:bookworm-slim=docker-image://mirror.example/hub/library/debian:bookworm-slim",
        "-t kxed-template-smoke:local /tmp/app",
    ] {
        assert!(args.contains(expected), "{expected}: {args}");
    }
    assert!(!args.contains("--pull"), "{args}");
}

#[test]
fn without_a_mirror_the_build_resolves_images_as_written() {
    let args = build_args(DOCKERFILE, "abc", None, Path::new("/tmp/app")).join(" ");
    assert_eq!(
        args,
        "build --progress=plain --build-arg KXED_REVISION=abc -t kxed-template-smoke:local /tmp/app"
    );
}

#[test]
fn each_variant_runs_with_the_entry_its_preflight_line_names() {
    let runs: Vec<String> = VARIANTS
        .iter()
        .map(|variant| run_args("c1", variant.preflight).join(" "))
        .collect();
    assert_eq!(
        runs,
        [
            "run --detach --name c1 --env KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true --publish 127.0.0.1::9090/tcp kxed-template-smoke:local",
            "run --detach --name c1 --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer --publish 127.0.0.1::9090/tcp kxed-template-smoke:local",
        ]
    );
    let manifests: Vec<String> = VARIANTS.iter().map(|variant| variant.manifest()).collect();
    assert!(manifests[0].contains("kxed = { path = \"kxed/crates/kxed\" }\n"));
    assert!(
        manifests[1]
            .contains("kxed = { path = \"kxed/crates/kxed\", features = [\"security\"] }\n")
    );
}

#[test]
fn the_security_variant_rewrites_only_the_preflight_line_of_the_shipped_template() {
    let template =
        std::fs::read_to_string(support::workspace_root().join("deploy/template/Dockerfile"))
            .unwrap();
    let rewritten = with_preflight(&template, SECURITY_PREFLIGHT).unwrap();
    let changed: Vec<(&str, &str)> = template
        .lines()
        .zip(rewritten.lines())
        .filter(|(before, after)| before != after)
        .collect();
    assert_eq!(
        changed,
        [(
            "RUN KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true /usr/local/bin/my-app config check",
            "RUN KXED__SECURITY__TRUSTED_PROXY__POLICY=peer /usr/local/bin/my-app config check",
        )]
    );
    assert!(with_preflight(DOCKERFILE, SECURITY_PREFLIGHT).is_err());
}

#[test]
fn the_unchanged_template_must_fail_on_the_unset_policy() {
    let unset = "#14 0.31 Error: server.http.bind 0.0.0.0:8080 is reachable beyond loopback while security.trusted_proxy.policy is unset";
    assert!(rejection(false, unset).is_ok());
    assert!(rejection(true, unset).is_err());
    let other = rejection(false, "#9 12.0 error[E0432]: unresolved import").unwrap_err();
    assert!(other.to_string().contains("unresolved import"), "{other}");
}
