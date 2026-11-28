use super::args::{full_backend_env, run_args, SECRETS};

#[test]
fn every_node_gets_a_fixed_address_and_the_others_as_seeds() {
    let image = "kxed-upgrade-mix:abc";
    let args = run_args(1, image, (20001, 20002), &full_backend_env(), &SECRETS).join(" ");
    for expected in [
        "--name kxed-upgrade-mix-1",
        "--ip 172.31.97.11",
        "--publish 127.0.0.1:20001:8080",
        "--publish 127.0.0.1:20002:9090",
        "--volume kxed-upgrade-mix-data:/var/lib/kxed",
        "--env KXED__TASKS__STORAGE__URL=sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc",
        "--env KXED__DATABASE__URL=sqlite:///var/lib/kxed/business.sqlite?mode=rwc",
        "--env KXED__FABRIC__CLUSTER__BIND=172.31.97.11:7900",
        "--env KXED__FABRIC__SEEDS=172.31.97.10:7901,172.31.97.12:7901",
        "--env KXED__FABRIC__PLACEMENT__QUORUM=2",
        "--env KXED__FABRIC__PSK kxed-upgrade-mix:abc",
    ] {
        assert!(args.contains(expected), "{expected} missing from {args}");
    }
    assert!(args.ends_with(" kxed-upgrade-mix:abc"), "{args}");
    for secret in SECRETS {
        assert!(
            !args.contains(&format!("{secret}=")),
            "{secret} must not carry its value in argv"
        );
    }
}
