use super::{binaries, wire_names};
use std::collections::BTreeMap;

fn check(files: &[(&str, &str)]) -> Vec<String> {
    let sources: BTreeMap<String, String> = files
        .iter()
        .map(|(name, source)| ((*name).to_owned(), (*source).to_owned()))
        .collect();
    let names: Vec<String> = sources.keys().cloned().collect();
    let read = |name: &str| sources.get(name).cloned();
    wire_names::failures(&binaries::binaries(&names, &read), &read)
}

const MANIFEST: (&str, &str) = ("crates/app/Cargo.toml", "[package]\n");

#[test]
fn two_events_with_one_type_name_in_one_test_binary_fail_with_both_locations() {
    let found = check(&[
        MANIFEST,
        (
            "crates/app/tests/integration/main.rs",
            "mod durable;\nmod orders;\n",
        ),
        (
            "crates/app/tests/integration/durable/mod.rs",
            "pub mod after_commit;\n",
        ),
        (
            "crates/app/tests/integration/durable/after_commit.rs",
            "#[event]\npub struct Shipped {\n    n: u32,\n}\n",
        ),
        (
            "crates/app/tests/integration/orders.rs",
            "use kxed::prelude::*;\n\n/// 发货。\n#[kxed::event]\n#[derive(Debug)]\npub struct Shipped;\n",
        ),
        ("crates/app/tests/other.rs", "#[event]\nstruct Shipped;\n"),
    ]);
    assert_eq!(
        found,
        vec![
            "crates/app/tests/integration/orders.rs:4: Event name `Shipped` is already declared at crates/app/tests/integration/durable/after_commit.rs:1 in the binary built from crates/app/tests/integration/main.rs, so every App::start in it fails; rename one type or give it #[event(name = \"..\")]"
        ]
    );
}

#[test]
fn task_names_and_aliases_share_one_namespace_per_binary() {
    let found = check(&[
        MANIFEST,
        (
            "crates/app/tests/tasks.rs",
            "#[path = \"shared/bill.rs\"]\nmod bill;\n\n#[task]\nimpl NormalTask for Invoice {\n}\n\n#[task(\n    max_input = 64,\n    aliases = [\"Legacy\", \"Old\"],\n)]\nimpl NormalTask for Receipt {\n}\n",
        ),
        (
            "crates/app/tests/shared/bill.rs",
            "#[task(name = \"Invoice\", queue = \"name\")]\nimpl kxed::task::NormalTask for Bill {}\n\n#[task(aliases = [\"Old\"])]\nimpl NormalTask for Note {}\n",
        ),
        (
            "crates/app/tests/alone.rs",
            "#[path = \"shared/bill.rs\"]\nmod bill;\n",
        ),
    ]);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].starts_with("crates/app/tests/shared/bill.rs:1: Task name `Invoice` is already declared at crates/app/tests/tasks.rs:4 in the binary built from crates/app/tests/tasks.rs"));
    assert!(found[1].starts_with("crates/app/tests/shared/bill.rs:4: Task name `Old` is already declared at crates/app/tests/tasks.rs:8"));
}

#[test]
fn an_explicit_name_or_another_kind_does_not_collide() {
    let found = check(&[
        MANIFEST,
        (
            "crates/app/tests/fine.rs",
            "#[event(name = \"orders.shipped\")]\npub struct Shipped;\n\n#[event]\npub struct ShippedAgain;\n\n#[task]\nimpl NormalTask for Shipped {}\n\n#[tokio::test]\nasync fn task() {}\n",
        ),
    ]);
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_rejection_test_may_collide_inside_its_own_file_only() {
    let collision = "mod billing {\n    #[kxed_runtime::event::event]\n    pub struct Notice;\n}\nmod chat {\n    #[kxed_runtime::event::event]\n    pub struct Notice;\n}\n";
    let manifest = ("crates/runtime/Cargo.toml", "[package]\n");
    let alone = check(&[
        manifest,
        ("crates/runtime/tests/event/naming.rs", collision),
    ]);
    assert_eq!(alone, Vec::<String>::new());
    let elsewhere = "mod naming;\n#[event]\npub struct Notice;\n";
    let found = check(&[
        manifest,
        ("crates/runtime/tests/event/naming.rs", collision),
        ("crates/runtime/tests/event/main.rs", elsewhere),
    ]);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].starts_with("crates/runtime/tests/event/naming.rs:2: Event name `Notice` is already declared at crates/runtime/tests/event/main.rs:2"));
}

#[test]
fn integration_tests_link_the_production_lib_but_not_its_unit_tests() {
    let lib = "mod ledger;\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod probe_tests;\n";
    let found = check(&[
        MANIFEST,
        ("crates/app/src/lib.rs", lib),
        (
            "crates/app/src/ledger.rs",
            "#[task(dead_letter)]\nimpl NormalTask for Ledger {}\n",
        ),
        ("crates/app/src/tests.rs", "#[event]\nstruct Probe;\n"),
        (
            "crates/app/src/probe_tests.rs",
            "#[task]\nimpl NormalTask for Ledger {}\n",
        ),
        (
            "crates/app/tests/ledger.rs",
            "#[task]\nimpl NormalTask for Ledger {}\n#[event]\nstruct Probe;\n",
        ),
    ]);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].starts_with("crates/app/src/ledger.rs:1: Task name `Ledger` is already declared at crates/app/tests/ledger.rs:1 in the binary built from crates/app/tests/ledger.rs"));
    assert!(found[1].starts_with("crates/app/src/probe_tests.rs:1: Task name `Ledger` is already declared at crates/app/src/ledger.rs:1 in the binary built from crates/app/src/lib.rs"));
}
