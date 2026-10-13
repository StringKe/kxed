use crate::code_shape::waits;
use std::path::Path;

fn flagged(path: &str, lines: &[&str]) -> Vec<String> {
    waits::failures(Path::new(path), lines)
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn literal_elapsed_upper_bounds_are_rejected_outside_loop_windows() {
    let lines = [
        "    assert!(started.elapsed() < Duration::from_secs(5));",
        "        started.elapsed() <= std::time::Duration::from_millis(1_500),",
        "    while started.elapsed() < Duration::from_secs(12) {",
        "    assert!(started.elapsed() < geometric_midpoint(fast, slow));",
        "    assert!(started.elapsed() < Duration::from_millis(400));",
    ];
    assert_eq!(flagged("crates/x/tests/bound.rs", &lines), ["1", "2", "5"]);
    assert!(waits::failures(Path::new("crates/x/src/bound.rs"), &lines).is_empty());
}

#[test]
fn literal_socket_timeouts_are_rejected_in_test_files() {
    let lines = [
        "    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;",
        "    stream.set_read_timeout(Some(Duration::from_secs(5)))?;",
        "        .connect_timeout(Duration::from_secs(5))",
        "    stream.set_write_timeout(Some(std::time::Duration::from_millis(2_000)))?;",
        "    let stream = TcpStream::connect_timeout(",
        "        &addr, Duration::from_secs(3))?;",
        "    let mut stream = TcpStream::connect_timeout(&addr, EVENT_LIMIT)?;",
        "    stream.set_read_timeout(Some(EVENT_LIMIT))?;",
        "        .connect_timeout(EVENT_LIMIT)",
        "    socket.set_read_timeout(Some(Duration::from_millis(200)))?;",
        "    stream.set_read_timeout(None)?;",
    ];
    assert_eq!(
        flagged("plugins/x/src/tests/stateful/sql.rs", &lines),
        ["1", "2", "3", "4", "5"]
    );
    assert!(waits::failures(Path::new("tools/x/src/protocol/sockets.rs"), &lines).is_empty());
}

#[test]
fn upper_bounds_on_a_measured_binding_are_rejected() {
    let lines = [
        "    let elapsed = started.elapsed();",
        "    assert!(elapsed < Duration::from_secs(2), \"{elapsed:?}\");",
        "        elapsed < Duration::from_millis(500),",
        "        result.is_err() && elapsed >= window && elapsed < Duration::from_secs(1)",
        "    let mut waited = started.elapsed();",
        "    assert!(waited <= Duration::from_millis(2_050), \"{waited:?}\");",
        "    assert!(elapsed < geometric_midpoint(fast, slow));",
        "    assert!(elapsed < window / 2);",
        "    assert!(waited <= budget + Duration::from_millis(50));",
        "    assert!(retry_after <= Duration::from_secs(1));",
        "    assert!(self.elapsed < Duration::from_secs(1));",
        "    while elapsed < Duration::from_secs(12) {",
        "    assert!(elapsed >= Duration::from_millis(400));",
    ];
    assert_eq!(
        flagged("crates/x/src/storage/gate_tests.rs", &lines),
        ["2", "3", "4", "6"]
    );
}
