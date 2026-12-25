use super::{boot, harness, lock_key, prefix, until_async};
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugins::redis::RedisPool;
use kxed_plugins::redis::fred::interfaces::KeysInterface;
use std::path::PathBuf;
use std::process::{Child, Command};

const CHILD_DIR: &str = "KXED_TEST_CACHE_LOCK_CHILD_DIR";
const CHILD_PREFIX: &str = "KXED_TEST_CACHE_LOCK_CHILD_PREFIX";
const SCENARIO: &str = "processes::a_stopped_holder_cannot_release_the_next_process_lock";

async fn holder_entry(dir: PathBuf) {
    let prefix = std::env::var(CHILD_PREFIX).expect("set by the cache lock parent");
    let (mut running, cache) = boot(harness(&prefix)).await;
    let held = cache
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("the child is the first owner");
    std::fs::write(dir.join("locked"), b"").unwrap();
    until_async("the parent to allow the old owner to release", async || {
        dir.join("release").exists()
    })
    .await;
    assert!(
        !held.release().await.unwrap(),
        "the resumed old owner must not release the new owner's lock"
    );
    std::fs::write(dir.join("released"), b"").unwrap();
    running.shutdown().await.unwrap();
}

struct Holder {
    child: Child,
    dir: tempfile::TempDir,
}

impl Holder {
    async fn spawn(prefix: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", SCENARIO, "--ignored", "--nocapture"])
            .env(CHILD_DIR, dir.path())
            .env(CHILD_PREFIX, prefix)
            .spawn()
            .unwrap();
        let holder = Self { child, dir };
        until_async("the child to acquire the lock", async || {
            holder.dir.path().join("locked").exists()
        })
        .await;
        holder
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([name, &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success(), "kill {name}: {status}");
    }

    async fn stop(&self) {
        self.signal("-STOP");
        until_async(
            "the holder process to enter the stopped state",
            async || {
                let output = Command::new("ps")
                    .args(["-o", "stat=", "-p", &self.child.id().to_string()])
                    .output()
                    .unwrap();
                assert!(output.status.success(), "ps failed");
                String::from_utf8(output.stdout).unwrap().contains('T')
            },
        )
        .await;
    }

    async fn finish(&mut self) {
        until_async("the resumed holder to exit", async || {
            match self.child.try_wait().unwrap() {
                Some(status) => {
                    assert!(status.success(), "the holder failed: {status}");
                    true
                }
                None => false,
            }
        })
        .await;
        assert!(self.dir.path().join("released").exists());
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_stopped_holder_cannot_release_the_next_process_lock() {
    // 复用同一测试入口，避免真实库轮次把独立的子进程入口当作用例运行。
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        holder_entry(PathBuf::from(dir)).await;
        return;
    }
    let prefix = prefix("lock-stop");
    let (mut running, cache) = boot(harness(&prefix)).await;
    let pool = running.state::<RedisPool>().unwrap();
    let mut holder = Holder::spawn(&prefix).await;
    assert!(
        cache
            .try_lock("job", UNTESTED_LEASE)
            .await
            .unwrap()
            .is_none()
    );
    holder.stop().await;
    assert!(
        cache
            .try_lock("job", UNTESTED_LEASE)
            .await
            .unwrap()
            .is_none()
    );

    // 在确认 SIGSTOP 后缩短服务端期限，接管成功即证明冻结已跨过 TTL。
    let expired: i64 = pool
        .pexpire(lock_key(&prefix, "job"), 1, None)
        .await
        .unwrap();
    assert_eq!(expired, 1);
    let mut next = None;
    until_async(
        "the parent to take over the frozen owner's expired lock",
        async || {
            next = cache.try_lock("job", UNTESTED_LEASE).await.unwrap();
            next.is_some()
        },
    )
    .await;
    let next = next.expect("the new owner holds the lock before SIGCONT");
    assert!(!holder.dir.path().join("released").exists());
    std::fs::write(holder.dir.path().join("release"), b"").unwrap();
    holder.signal("-CONT");
    holder.finish().await;

    assert!(
        cache
            .try_lock("job", UNTESTED_LEASE)
            .await
            .unwrap()
            .is_none(),
        "the old owner's completed release must leave the new owner's lock held"
    );
    assert!(next.release().await.unwrap());
    let final_owner = cache
        .try_lock("job", UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("only the new owner can release its lock");
    assert!(final_owner.release().await.unwrap());
    running.shutdown().await.unwrap();
}
