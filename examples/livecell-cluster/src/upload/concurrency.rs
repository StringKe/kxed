use super::tests::{key, request, Scratch};
use super::*;
use std::io::{BufRead, Read};
use std::process::{Child, Command, Stdio};

const WORKERS: usize = 8;
const CHILD_DIR: &str = "KXED_UPLOAD_BUDGET_CHILD_DIR";
const CHILD_MODE: &str = "KXED_UPLOAD_BUDGET_CHILD_MODE";
const CHILD_ID: &str = "KXED_UPLOAD_BUDGET_CHILD_ID";

struct Worker(Child);

impl Worker {
    fn spawn(dir: &Path, mode: &str, id: usize) -> Self {
        Self(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "upload::concurrency::budget_worker_entry",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD_DIR, dir)
                .env(CHILD_MODE, mode)
                .env(CHILD_ID, id.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        )
    }

    fn wait_for(&mut self, marker: &str) {
        let mut output = std::io::BufReader::new(self.0.stdout.as_mut().unwrap());
        loop {
            let mut line = String::new();
            assert_ne!(
                output.read_line(&mut line).unwrap(),
                0,
                "worker exited before becoming ready"
            );
            if line.contains(marker) {
                break;
            }
        }
    }

    fn release(&mut self) {
        self.0.stdin.take().unwrap().write_all(&[1]).unwrap();
    }

    fn finish(&mut self) {
        assert!(self.0.wait().unwrap().success(), "upload worker failed");
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn concurrent_uploads(scratch: &Scratch, mode: &str) {
    let mut workers: Vec<_> = (0..WORKERS)
        .map(|id| Worker::spawn(&scratch.0, mode, id))
        .collect();
    for worker in &mut workers {
        worker.wait_for("UPLOAD_READY");
    }
    for worker in &mut workers {
        worker.release();
    }
    for worker in &mut workers {
        worker.finish();
    }
    let _lock = lock_directory(&scratch.0).unwrap();
    assert_budget(&scratch.0);
}

fn assert_budget(dir: &Path) {
    let files = listing(dir).unwrap();
    assert!(files.len() <= MAX_STORED_FILES);
    assert!(files.iter().map(|file| file.bytes).sum::<u64>() <= MAX_STORED_BYTES);
    assert!(files.iter().all(|file| !file.staging()));
}

#[test]
fn concurrent_processes_respect_the_page_file_budget() {
    let scratch = Scratch::new();
    for id in 0..MAX_FILES_PER_PAGE - 1 {
        store(
            &scratch.0,
            &key(),
            request("page", &format!("seed{id}"), b"seed"),
        )
        .unwrap();
    }
    concurrent_uploads(&scratch, "page");
    assert_eq!(listing(&scratch.0).unwrap().len(), MAX_FILES_PER_PAGE);
    let accepted = (0..WORKERS)
        .filter(|id| {
            scratch
                .0
                .parent()
                .unwrap()
                .join(format!("accepted-{id}"))
                .exists()
        })
        .count();
    assert_eq!(accepted, 1);
}

#[test]
fn concurrent_processes_respect_the_global_file_budget() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(&scratch.0).unwrap();
    for id in 0..MAX_STORED_FILES - 1 {
        std::fs::write(scratch.0.join(format!("seed{id}-file")), b"seed").unwrap();
    }
    concurrent_uploads(&scratch, "files");
    assert_eq!(listing(&scratch.0).unwrap().len(), MAX_STORED_FILES);
}

#[test]
fn concurrent_processes_respect_the_global_byte_budget() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(&scratch.0).unwrap();
    let mut remaining = MAX_STORED_BYTES - 1;
    let mut id = 0;
    while remaining > 0 {
        let bytes = remaining.min(MAX_UPLOAD_BYTES as u64);
        std::fs::File::create(scratch.0.join(format!("seed{id}-file")))
            .unwrap()
            .set_len(bytes)
            .unwrap();
        remaining -= bytes;
        id += 1;
    }
    concurrent_uploads(&scratch, "bytes");
    assert_eq!(
        listing(&scratch.0)
            .unwrap()
            .iter()
            .filter(|file| file.name.starts_with("worker"))
            .count(),
        WORKERS
    );
}

#[test]
fn a_killed_process_releases_the_lock_and_its_staging_budget() {
    let scratch = Scratch::new();
    let mut worker = Worker::spawn(&scratch.0, "crash", 0);
    worker.wait_for("UPLOAD_LOCKED");
    let competing = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(scratch.0.join(LOCK_FILE))
        .unwrap();
    assert!(matches!(
        competing.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    worker.0.kill().unwrap();
    worker.0.wait().unwrap();
    competing.try_lock().unwrap();
    drop(competing);
    store(&scratch.0, &key(), request("page", "after-crash", b"new")).unwrap();
    assert_budget(&scratch.0);
    assert_eq!(
        std::fs::read(scratch.0.join("page-after-crash")).unwrap(),
        b"new"
    );
}

#[test]
#[ignore = "由并发测试以独立进程启动"]
fn budget_worker_entry() {
    let dir = PathBuf::from(
        std::env::var_os(CHILD_DIR).expect("upload worker requires a shared directory"),
    );
    let mode = std::env::var(CHILD_MODE).expect("upload worker requires a mode");
    let id = std::env::var(CHILD_ID).expect("upload worker requires an id");
    if mode == "crash" {
        let _lock = lock_directory(&dir).unwrap();
        std::fs::File::create(dir.join(".abandoned"))
            .unwrap()
            .set_len(MAX_STORED_BYTES)
            .unwrap();
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "UPLOAD_LOCKED").unwrap();
        stdout.flush().unwrap();
        std::io::stdin().read_exact(&mut [0]).unwrap();
        panic!("crash worker must be killed while holding the lock");
    }
    println!("UPLOAD_READY");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_exact(&mut [0]).unwrap();
    let page = if mode == "page" {
        "page".to_owned()
    } else {
        format!("worker{id}")
    };
    let bytes = vec![7; if mode == "bytes" { MAX_UPLOAD_BYTES } else { 8 }];
    let result = store(&dir, &key(), request(&page, &format!("upload{id}"), &bytes));
    if mode == "page" {
        if result.is_ok() {
            std::fs::write(
                dir.parent().unwrap().join(format!("accepted-{id}")),
                b"accepted",
            )
            .unwrap();
        }
    } else {
        result.unwrap();
    }
    let _lock = lock_directory(&dir).unwrap();
    assert_budget(&dir);
    assert!(
        listing(&dir)
            .unwrap()
            .iter()
            .filter(|file| file.name.starts_with(&format!("{page}-")))
            .count()
            <= MAX_FILES_PER_PAGE
    );
}
