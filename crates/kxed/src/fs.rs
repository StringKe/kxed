//! 异步写入受信目录中的单个文件。目录须已存在，期间不能移动目录或替换临时文件。
//! 提交前丢弃写入器会尝试删除临时文件。进程崩溃或目录权限变化可能留下临时文件。

use kxed_utils::fs::PendingRename;
use std::io;
use std::path::Path;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::task::spawn_blocking;

/// 重命名前对文件执行的操作。两种方式都不负责同步父目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// 等待所有写入完成并检查错误。
    Flush,
    /// 写入完成后，再以 `sync_all` 同步文件内容与元数据。
    SyncAll,
}

/// 写入全部字节并原子替换目标。按块提供数据时使用 [`AtomicFile`]。
pub async fn atomic_write(path: &Path, bytes: &[u8], durability: Durability) -> io::Result<()> {
    let mut output = AtomicFile::create(path).await?;
    output.write_all(bytes).await?;
    output.commit(durability).await
}

/// 在目标所在目录独占创建临时文件。只有 [`Self::commit`] 成功后新内容才对目标路径可见。
#[must_use = "未提交时会尝试删除临时文件"]
pub struct AtomicFile {
    open: Option<(File, PendingRename)>,
}

impl AtomicFile {
    /// 创建空的写入器，沿用系统默认的文件创建权限。
    pub async fn create(path: &Path) -> io::Result<Self> {
        let path = path.to_path_buf();
        let (file, pending) = spawn_blocking(move || PendingRename::create(&path, None)).await??;
        Ok(Self {
            open: Some((File::from_std(file), pending)),
        })
    }

    /// 按顺序追加一块。写入报错或被取消后，禁止继续写入或提交部分内容。
    pub async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut open = self.take_open()?;
        open.0.write_all(bytes).await?;
        self.open = Some(open);
        Ok(())
    }

    /// 检查写入结果并按要求同步文件，再同目录重命名。最后一次等待之后直接替换，
    /// 避免取消异步任务时后台仍可提交。
    pub async fn commit(mut self, durability: Durability) -> io::Result<()> {
        let (mut file, pending) = self.take_open()?;
        file.flush().await?;
        if durability == Durability::SyncAll {
            file.sync_all().await?;
        }
        drop(file);
        pending.commit()
    }

    /// 放弃本次写入并等待临时文件清理。
    pub async fn abort(mut self) -> io::Result<()> {
        if let Some((file, pending)) = self.open.take() {
            drop(file.into_std().await);
            spawn_blocking(move || pending.abort()).await??;
        }
        Ok(())
    }

    fn take_open(&mut self) -> io::Result<(File, PendingRename)> {
        self.open
            .take()
            .ok_or_else(|| io::Error::other("文件写入曾失败或被取消"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[tokio::test]
    async fn commit_replaces_only_after_all_chunks_and_accepts_empty_files() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("output");
        for durability in [Durability::Flush, Durability::SyncAll] {
            atomic_write(&target, b"", durability).await.unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"");

            let mut output = AtomicFile::create(&target).await.unwrap();
            for chunk in [b"abc".as_slice(), b"", b"def"] {
                output.write_all(chunk).await.unwrap();
                assert_eq!(fs::read(&target).unwrap(), b"");
            }
            output.commit(durability).await.unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"abcdef");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[tokio::test]
    async fn abort_drop_and_failed_commit_leave_no_partial_file() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("output");
        let mut output = AtomicFile::create(&target).await.unwrap();
        output.write_all(b"incomplete").await.unwrap();
        output.abort().await.unwrap();
        drop(AtomicFile::create(&target).await.unwrap());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        fs::create_dir(&target).unwrap();
        assert!(
            atomic_write(&target, b"collision", Durability::Flush)
                .await
                .is_err()
        );
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn cancelling_a_write_prevents_later_commit_of_its_prefix() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = tempdir().unwrap();
            let target = dir.path().join("output");
            fs::write(&target, b"existing").unwrap();
            let mut output = AtomicFile::create(&target).await.unwrap();

            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || {
                let _ = wait.blocking_recv();
            });
            {
                let mut write = std::pin::pin!(async {
                    output.write_all(b"first").await?;
                    output.write_all(b"second").await
                });
                assert!(futures_util::poll!(&mut write).is_pending());
            }
            release.send(()).unwrap();
            busy.await.unwrap();

            assert!(output.commit(Durability::Flush).await.is_err());
            assert_eq!(fs::read(&target).unwrap(), b"existing");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        });
    }
}
