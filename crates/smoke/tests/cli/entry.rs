//! 不带参数与带 `serve` 是同一条服务路径；全局选项里 `-v` 对它生效，只作用于命令结果的选项被拒绝。

use crate::service::{request, Service};
use crate::support::{cli, Workdir, INFO_LINE};

#[test]
fn serve_and_no_arguments_both_run_the_service() {
    for args in [&[][..], &["serve"][..]] {
        let work = Workdir::create();
        let service = Service::start(&work, args, &[]);
        let (status, body) = request(service.addrs.http, "GET", "/hi").expect("GET /hi");
        assert_eq!((status, body.as_str()), (200, "hello-kxed"), "{args:?}");
        assert!(service.addrs.management.is_some(), "{args:?}");
        service.stop();
    }
}

/// `RUST_LOG=error` 下启动日志不出现，`serve -v` 把级别提到 info；`--json` 与 `--color` 在 serve 上没有对象，以 64 拒绝而不是忽略。
#[test]
fn serve_honors_verbosity_and_refuses_result_options() {
    let work = Workdir::create();
    let quiet = [("RUST_LOG", "error")];
    for (args, logged) in [(&["serve"][..], false), (&["serve", "-v"][..], true)] {
        let service = Service::start(&work, args, &quiet);
        let output = service.process.output();
        assert_eq!(output.contains(INFO_LINE), logged, "{args:?}: {output}");
        service.stop();
    }
    for args in [
        &["serve", "--json"][..],
        &["--json"][..],
        &["serve", "--color", "never"][..],
    ] {
        let refused = cli(&work, args);
        refused.expect_code(64);
        assert!(refused.stdout.is_empty(), "{args:?}: {refused}");
        assert!(
            refused.stderr.contains("applies to commands"),
            "{args:?}: {refused}"
        );
    }
}
