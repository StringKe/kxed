//! 超时回 503 后，已发出的写入仍会在存储恢复后落盘：替身在存储一侧排队执行写入与复制，客户端丢弃 future 无法中止，与经代理和套接字缓冲发完 body 的真实请求一致。

use super::{anonymous, request, token_key};
use crate::livecell::object_upload::ObjectStoreUploads;
use futures_util::stream::BoxStream;
use kxed_core::testing::STORAGE_SETTLE;
use kxed_livecell::LiveErrorKind;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
    ObjectStoreExt, PutMultipartOptions, PutOptions, PutPayload, PutResult, Result,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const PAGE: &str = "0123456789abcdef0123456789abcdef";
const FIELD: &str = "field:attachment";
const STALLED: Duration = Duration::from_millis(20);

/// 写入与复制在 `open` 置位之前停在存储一侧，置位后执行并计入 `landed`。
#[derive(Debug)]
struct Held {
    inner: Arc<InMemory>,
    open: watch::Receiver<bool>,
    landed: Arc<AtomicUsize>,
}

impl Held {
    fn later<T: Send + 'static>(
        &self,
        operation: impl Future<Output = Result<T>> + Send + 'static,
    ) -> tokio::task::JoinHandle<Result<T>> {
        let mut open = self.open.clone();
        let landed = self.landed.clone();
        tokio::spawn(async move {
            let _ = open.wait_for(|open| *open).await;
            let outcome = operation.await;
            landed.fetch_add(1, Ordering::SeqCst);
            outcome
        })
    }
}

impl std::fmt::Display for Held {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Held({})", self.inner)
    }
}

/// `ObjectStore` 由 `async_trait` 声明，本 crate 不依赖它，这里手写展开后的签名。
type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

impl ObjectStore for Held {
    fn put_opts<'s, 'l, 'f>(
        &'s self,
        location: &'l Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> Pending<'f, PutResult>
    where
        's: 'f,
        'l: 'f,
        Self: 'f,
    {
        let (inner, location) = (self.inner.clone(), location.clone());
        let put = self.later(async move { inner.put_opts(&location, payload, opts).await });
        Box::pin(async move { put.await.expect("held put") })
    }

    fn put_multipart_opts<'s, 'l, 'f>(
        &'s self,
        location: &'l Path,
        opts: PutMultipartOptions,
    ) -> Pending<'f, Box<dyn MultipartUpload>>
    where
        's: 'f,
        'l: 'f,
        Self: 'f,
    {
        self.inner.put_multipart_opts(location, opts)
    }

    fn get_opts<'s, 'l, 'f>(
        &'s self,
        location: &'l Path,
        options: GetOptions,
    ) -> Pending<'f, GetResult>
    where
        's: 'f,
        'l: 'f,
        Self: 'f,
    {
        self.inner.get_opts(location, options)
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        self.inner.delete_stream(locations)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        self.inner.list(prefix)
    }

    fn list_with_delimiter<'s, 'l, 'f>(
        &'s self,
        prefix: Option<&'l Path>,
    ) -> Pending<'f, ListResult>
    where
        's: 'f,
        'l: 'f,
        Self: 'f,
    {
        self.inner.list_with_delimiter(prefix)
    }

    fn copy_opts<'s, 'a, 'b, 'f>(
        &'s self,
        from: &'a Path,
        to: &'b Path,
        options: CopyOptions,
    ) -> Pending<'f, ()>
    where
        's: 'f,
        'a: 'f,
        'b: 'f,
        Self: 'f,
    {
        let (inner, from, to) = (self.inner.clone(), from.clone(), to.clone());
        let copy = self.later(async move { inner.copy_opts(&from, &to, options).await });
        Box::pin(async move { copy.await.expect("held copy") })
    }
}

struct Stalled {
    uploads: ObjectStoreUploads,
    inner: Arc<InMemory>,
    open: watch::Sender<bool>,
    landed: Arc<AtomicUsize>,
}

fn stalled() -> Stalled {
    let inner = Arc::new(InMemory::new());
    let (open, receiver) = watch::channel(false);
    let landed = Arc::new(AtomicUsize::new(0));
    let held = Held {
        inner: inner.clone(),
        open: receiver,
        landed: landed.clone(),
    };
    let uploads = ObjectStoreUploads::new(Arc::new(held), "uploads", token_key(1))
        .unwrap()
        .with_timeout(STALLED);
    Stalled {
        uploads,
        inner,
        open,
        landed,
    }
}

impl Stalled {
    /// 恢复存储，等迟到的那次写入落盘，再等它被删掉；只看「没有对象」证明不了写入发生过。
    async fn resume_and_settle(&self) {
        self.open.send_replace(true);
        until_async("the late write lands and is removed", async || {
            self.landed.load(Ordering::SeqCst) == 1 && self.page_objects().await == 0
        })
        .await;
    }

    async fn page_objects(&self) -> usize {
        let prefix = Path::from_iter(["uploads", PAGE]);
        let listed = self.inner.list_with_delimiter(Some(&prefix)).await;
        listed.unwrap().objects.len()
    }
}

#[tokio::test]
async fn a_relayed_upload_that_lands_after_its_timeout_is_removed() {
    let stalled = stalled();
    let error = stalled
        .uploads
        .put(request("late.bin", b"late"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Unavailable, "{error:?}");
    stalled.resume_and_settle().await;
}

/// 复制超时的回报回 503，暂存对象留给浏览器重新回报；迟到的复制写出的最终对象没有 token 指向，同样删掉。
#[tokio::test]
async fn a_direct_completion_whose_copy_lands_after_its_timeout_is_removed() {
    let stalled = stalled();
    let viewer = anonymous();
    let staged = Path::from(format!("uploads/_staging/{PAGE}/grant-a.pdf"));
    stalled.inner.put(&staged, "%PDF".into()).await.unwrap();
    let token =
        stalled
            .uploads
            .token_key
            .sign_scoped(&format!("{staged}/4"), &[PAGE, FIELD], &viewer);
    let error = stalled
        .uploads
        .complete(&token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Unavailable, "{error:?}");
    stalled.resume_and_settle().await;
    assert!(stalled.inner.head(&staged).await.is_ok());
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}
