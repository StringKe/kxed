mod bench_compare;
mod bump_version;
mod ci_fast;
mod ci_redis;
mod clients;
mod code_shape;
mod compose;
mod config_check;
mod db_outage;
mod default_process_smoke;
#[cfg(unix)]
mod disk_full;
mod docs_check;
mod doctor;
mod ec2_env;
mod fabric_failure_smoke;
mod fly_cluster;
mod full_backend_token;
mod fuzz;
mod gate;
mod guide_check;
mod hooks;
mod k8s_rolling;
mod k8s_runtime;
mod kustomize;
mod livecell_cluster_smoke;
mod manifest_check;
mod mixed_cluster;
mod package;
mod perf_smoke;
mod protocol;
mod publish;
mod publish_plan;
mod readme_consumer;
mod reliability;
mod rooms_cluster;
mod rust_lines;
mod services;
mod shutdown_load;
#[cfg(unix)]
mod slow_disk;
mod support;
mod target_gc;
mod task_cluster_smoke;
mod upgrade_mix;
mod verify_all;
mod vm;
mod ws_blackhole;

use anyhow::{Result, bail};

fn main() {
    if let Err(error) = dispatch(std::env::args().skip(1).collect()) {
        eprintln!("FAIL: {error:#}");
        std::process::exit(1);
    }
}

fn dispatch(mut args: Vec<String>) -> Result<()> {
    if args.is_empty() {
        print_help();
        bail!("a command is required");
    }
    let command = args.remove(0);
    match command.as_str() {
        "code-shape" => code_shape::run(args),
        "clients" => clients::run(args),
        "docs-check" => docs_check::run(args),
        "manifest-check" => no_arguments(&command, args, manifest_check::run),
        "target-gc" => target_gc::run(args),
        "perf-smoke" => perf_smoke::run(args),
        "verify-all" => verify_all::run(args),
        "ws-blackhole" => no_arguments(&command, args, ws_blackhole::run),
        "fuzz" => fuzz::run(args),
        "reliability" => reliability::run(args),
        "gate" => gate::run(args),
        "ci-fast" => ci_fast::run(args),
        "ci-redis" => ci_redis::run(args),
        "hooks" => hooks::run(args),
        "release" => gate::release(args),
        "doctor" => doctor::run(args),
        "config-check" => config_check::run(args),
        "compose-contract" => no_arguments(&command, args, compose::run),
        "services" => services::run(args),
        "bench-compare" => bench_compare::run(args),
        "package" => no_arguments(&command, args, package::run),
        "publish-plan" => no_arguments(&command, args, publish_plan::run),
        "publish" => publish::run(args),
        "bump-version" => bump_version::run(args),
        "guide-check" => guide_check::run(args),
        "readme-consumer" => readme_consumer::run(args),
        "protocol-smoke" => protocol::run(args),
        "full-backend-token" => full_backend_token::run(args),
        "default-process-smoke" => no_arguments(&command, args, default_process_smoke::run),
        "livecell-cluster-smoke" => no_arguments(&command, args, livecell_cluster_smoke::run),
        "task-cluster-smoke" => no_arguments(&command, args, task_cluster_smoke::run),
        "fabric-failure-smoke" => no_arguments(&command, args, fabric_failure_smoke::run),
        "shutdown-load" => no_arguments(&command, args, shutdown_load::run),
        "rooms-cluster" => no_arguments(&command, args, rooms_cluster::run),
        "mixed-cluster" => no_arguments(&command, args, mixed_cluster::run),
        "fly-cluster" => fly_cluster::run(&args),
        "db-outage" => db_outage::run(&args),
        #[cfg(unix)]
        "disk-full" => disk_full::run(&args),
        #[cfg(unix)]
        "slow-disk" => slow_disk::run(&args),
        "ec2-env-contract" => no_arguments(&command, args, ec2_env::run),
        "kustomize-contract" => {
            let overlay = one_argument(&command, args)?;
            kustomize::run(&overlay)
        }
        "kustomize-prepare" => kustomize::prepare::run(&one_argument(&command, args)?),
        "upgrade-mix" => upgrade_mix::run(args),
        "vm" => vm::run(args),
        "k8s-rolling" => no_arguments(&command, args, k8s_rolling::run),
        "k8s-runtime" => k8s_runtime::run(args),
        "kustomize-parse" => kustomize::parse::run(&args),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        _ => bail!("unknown xtask command: {command}"),
    }
}

fn no_arguments(command: &str, args: Vec<String>, run: fn() -> Result<()>) -> Result<()> {
    if !args.is_empty() {
        bail!("{command} accepts no arguments");
    }
    run()
}

fn one_argument(command: &str, args: Vec<String>) -> Result<String> {
    if args.len() != 1 {
        bail!("{command} requires exactly one argument");
    }
    Ok(args.into_iter().next().expect("length checked"))
}

fn print_help() {
    println!(
        "cargo xtask <command>\n\n\
         commands:\n\
           code-shape\n\
           {clients}\n\
           docs-check\n\
           manifest-check\n\
           {target_gc}\n\
           {perf_smoke}\n\
           {verify_all}\n\
           {fuzz}\n\
           gate [--from <step>] [--only <step>] [--list]\n\
           {ci_fast}\n\
           {ci_redis}\n\
           {hooks}\n\
           release [--from <step>] [--only <step>] [--list]\n\
           {doctor}\n\
           {config_check}\n\
           reliability [--only <step>] [--list]\n\
           compose-contract\n\
           services env [--sql pg|mysql|tidb] [--kv redis|valkey] [--s3 rustfs] [--bench pg|mysql|redis|valkey]\n\
           services rounds [--sql pg|mysql|tidb] [--kv redis|valkey] [--s3 rustfs] [--only <round> | --affected <rev>] [--list]\n\
           bench-compare <baseline.json> <current.json> [--tolerance <0.01..=0.50>]\n\
           package\n\
           publish-plan\n\
           {publish}\n\
           {bump_version}\n\
           {guide_check}\n\
           {readme_consumer}\n\
           protocol-smoke [options]\n\
           full-backend-token [--jwt-key-file <path>] [--user <subject>]\n\
           default-process-smoke\n\
           livecell-cluster-smoke\n\
           task-cluster-smoke\n\
           fabric-failure-smoke\n\
           shutdown-load\n\
           ws-blackhole\n\
           rooms-cluster\n\
           mixed-cluster\n\
           {fly_cluster}\n\
           db-outage [pg|mysql|tidb|redis|valkey]...\n\
           disk-full [sqlite|pg|mysql|mysql-binlog|tidb|redis|valkey]...\n\
           slow-disk [sqlite|pg|mysql|tidb|redis|valkey]...\n\
           ec2-env-contract\n\
           kustomize-contract <overlay>\n\
           kustomize-prepare <context>\n\
           k8s-rolling\n\
           k8s-runtime [gateway|ingress|all]\n\
           {upgrade_mix}\n\
           {vm}\n\
           kustomize-parse <path>...",
        fuzz = fuzz::USAGE,
        ci_fast = ci_fast::USAGE,
        ci_redis = ci_redis::USAGE,
        hooks = hooks::USAGE,
        clients = clients::USAGE,
        perf_smoke = perf_smoke::USAGE,
        target_gc = target_gc::USAGE,
        doctor = doctor::USAGE,
        config_check = config_check::USAGE,
        verify_all = verify_all::USAGE,
        publish = publish::USAGE,
        bump_version = bump_version::USAGE,
        guide_check = guide_check::USAGE,
        readme_consumer = readme_consumer::USAGE,
        upgrade_mix = upgrade_mix::USAGE,
        vm = vm::USAGE,
        fly_cluster = fly_cluster::USAGE
    );
}
