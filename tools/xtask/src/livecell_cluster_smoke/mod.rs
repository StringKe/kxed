mod assert;
mod remount;
mod reply;
mod spawn;
mod ws;

use anyhow::{bail, Result};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_FAILURE_LOG_BYTES: usize = 1_048_576;

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("livecell-cluster-smoke requires POSIX signal semantics");
    }
    spawn::require_ports_available()?;
    let binary = spawn::build_example()?;
    spawn::require_ports_available()?;

    let temp_dir = tempfile::Builder::new()
        .prefix("kxed-livecell-cluster-smoke-")
        .tempdir()?;
    let shared_dir = temp_dir.path().join("shared");
    std::fs::create_dir_all(&shared_dir)?;
    let log_dir = temp_dir.path().join("logs");
    std::fs::create_dir_all(&log_dir)?;

    let mut nodes = spawn::spawn_nodes(&binary, &shared_dir, &log_dir)?;
    let result = assert::run_assertions(&mut nodes, &shared_dir);

    if let Err(error) = result {
        spawn::force_cleanup(&mut nodes);
        print_log("Node A", &nodes.log_a);
        print_log("Node B", &nodes.log_b);
        return Err(error);
    }
    spawn::require_ports_available()?;
    println!("PASS: livecell-cluster-smoke");
    Ok(())
}

fn print_log(name: &str, path: &Path) {
    if let Ok(file) = File::open(path) {
        let mut buf = Vec::new();
        let _ = std::io::Read::take(file, MAX_FAILURE_LOG_BYTES as u64).read_to_end(&mut buf);
        eprintln!("=== {name} Log ===");
        eprintln!("{}", String::from_utf8_lossy(&buf));
    }
}
