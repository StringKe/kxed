//! 不带参数与带 `serve` 是同一条服务路径。

use crate::service::{request, Service};
use crate::support::Workdir;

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
