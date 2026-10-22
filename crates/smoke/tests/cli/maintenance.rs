//! `down --secret-stdin` 从管道读自选口令：口令不进 argv，也不回写到 stdout 与 stderr；用它打开放行入口得到放行。

use crate::service::{request, Service};
use crate::support::{cli, cli_stdin, until, Workdir};

const SECRET: &str = "smoke-bypass-secret-0123456789-abcdefghij";

#[test]
fn down_secret_stdin_opens_the_bypass_path_and_is_never_printed() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    until("serves", || service.status("/hi") == 200);

    let down = cli_stdin(
        &work,
        &["down", "--force", "--secret-stdin", "--json"],
        &format!("{SECRET}\n"),
    );
    down.expect_code(0);
    assert!(!down.stdout.contains(SECRET), "{down}");
    assert!(!down.stderr.contains(SECRET), "{down}");
    assert!(down.json()["bypass"].is_null(), "{down}");

    until("enters maintenance", || service.status("/hi") == 503);
    let bypass = |secret: &str| {
        let path = format!("/_kxed/maintenance/{secret}");
        request(service.addrs.http, "GET", &path).expect(&path).0
    };
    assert_eq!(bypass(SECRET), 302);
    assert_eq!(bypass(&SECRET.replace('0', "1")), 503);

    cli(&work, &["up"]).expect_code(0);
    until("leaves maintenance", || service.status("/hi") == 200);
    service.stop();
}

#[test]
fn down_secret_stdin_with_an_empty_or_short_line_is_a_usage_error_that_changes_nothing() {
    let work = Workdir::create();
    let empty = cli_stdin(&work, &["down", "--force", "--secret-stdin"], "");
    empty.expect_code(64);
    assert!(empty.stderr.contains("stdin is empty"), "{empty}");

    let short = cli_stdin(&work, &["down", "--force", "--secret-stdin"], "too-short\n");
    short.expect_code(64);
    assert!(!short.stdout.contains("too-short"), "{short}");
    assert!(!short.stderr.contains("too-short"), "{short}");

    let service = Service::start(&work, &[], &[]);
    assert_eq!(service.status("/hi"), 200);
    service.stop();
}
