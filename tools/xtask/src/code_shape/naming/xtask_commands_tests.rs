use super::xtask_commands::{failures, MAIN};

#[test]
fn xtask_commands_start_with_their_module_and_call_run() {
    let main = [
        "        \"code-shape\" => code_shape::run(args),",
        "        \"compose-contract\" => no_arguments(&command, args, compose::run),",
        "        \"kustomize-prepare\" => kustomize::prepare::run(&one_argument(&command, args)?),",
        "        \"release\" => gate::release(args),",
        "        \"help\" | \"--help\" | \"-h\" => {",
        "        \"default-process-smoke\" => no_arguments(&command, args, default_smoke::run),",
        "        \"protocol-smoke\" => protocol::run_cli(args),",
    ];
    assert_eq!(
        failures(MAIN, &main),
        [
            "tools/xtask/src/main.rs:6: `default-process-smoke` dispatches to `default_smoke::run`; name the command after its module `default-smoke` and call the module's `run`",
            "tools/xtask/src/main.rs:7: `protocol-smoke` dispatches to `protocol::run_cli`; name the command after its module `protocol` and call the module's `run`",
        ]
    );
}
