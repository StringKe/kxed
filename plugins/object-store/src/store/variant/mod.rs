//! 上传图片的变体：[`ObjectStoreClient::variant`] 读出原图、生成缩略图，写到 `<key>.variants/<spec>`。
//! 原图字节、解码缓冲与缩略图都占读缓冲额度，解码在 blocking 线程上进行。

mod decode;

#[cfg(feature = "fuzz")]
pub use decode::fuzz_entry;

use super::{ObjectStoreClient, ObjectStoreError};
use object_store::path::Path;
use object_store::ObjectStoreExt;
use std::fmt;

/// 变体的单边上限，[`VariantSpec`] 的构造器把宽高截到 `1..=4096`。
const MAX_VARIANT_SIDE: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Encoding {
    Png,
    Jpeg,
    Webp,
}

/// 变体的宽高上限与输出格式：缩略图保持原图比例，缩到宽高之内，不放大；`Display` 是它在 key 里的段，如 `200x200.webp`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VariantSpec {
    width: u32,
    height: u32,
    encoding: Encoding,
}

impl VariantSpec {
    fn new(width: u32, height: u32, encoding: Encoding) -> Self {
        Self {
            width: width.clamp(1, MAX_VARIANT_SIDE),
            height: height.clamp(1, MAX_VARIANT_SIDE),
            encoding,
        }
    }

    pub fn png(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Png)
    }

    /// 质量 85；原图的透明通道被去掉。
    pub fn jpeg(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Jpeg)
    }

    /// 无损 WebP。
    pub fn webp(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Webp)
    }

    /// 变体的 `Content-Type`，下发时交给 [`ObjectStoreClient::inline`]。
    pub fn mime(&self) -> &'static str {
        match self.encoding {
            Encoding::Png => "image/png",
            Encoding::Jpeg => "image/jpeg",
            Encoding::Webp => "image/webp",
        }
    }

    fn extension(&self) -> &'static str {
        match self.encoding {
            Encoding::Png => "png",
            Encoding::Jpeg => "jpg",
            Encoding::Webp => "webp",
        }
    }
}

impl fmt::Display for VariantSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}x{}.{}",
            self.width,
            self.height,
            self.extension()
        )
    }
}

impl ObjectStoreClient {
    /// 按 `spec` 为图片 `path` 生成缩略图，写到 `<path>.variants/<spec>` 并返回这个 key；变体已存在时不读原图，直接返回。
    /// 原图不是 PNG、JPEG、GIF 或 WebP，解码失败，超过 32 MiB、单边 16384 或 4000 万像素时返回 [`ObjectStoreError::InvalidImage`]；
    /// 镜像写失败时删掉主存储上的变体再返回 [`ObjectStoreError::Mirror`]，再调用会重新生成。
    pub async fn variant(&self, path: &Path, spec: &VariantSpec) -> Result<Path, ObjectStoreError> {
        let key = Path::parse(format!("{path}.variants/{spec}"))
            .map_err(|error| ObjectStoreError::Store(error.into()))?;
        if self.exists(&key).await? {
            return Ok(key);
        }
        let size = self.head(path).await?.size;
        if size > decode::MAX_SOURCE_BYTES {
            return Err(ObjectStoreError::InvalidImage);
        }
        let held = self
            .read_budget
            .reserve(size + decode::decoder_alloc(size), self.timeout)
            .await?;
        let bytes = self.get(path).await?;
        let source_bytes = bytes.len() as u64;
        if source_bytes > decode::MAX_SOURCE_BYTES {
            return Err(ObjectStoreError::InvalidImage);
        }
        let source = bytes.clone();
        let probe = self
            .blocking(move || decode::probe(&source, decode::MAX_PIXELS))
            .await?;
        let output = probe
            .pixels
            .min(u64::from(spec.width) * u64::from(spec.height))
            * 4;
        let needed = source_bytes
            + decode::decoder_alloc(source_bytes)
            + 2 * probe.decoded_bytes
            + 3 * output;
        // 先归还探测用的额度再一次取足：持着它等补足时，并发的几张大图各占一段、互相等到超时。
        drop(held);
        let held = self.read_budget.reserve(needed, self.timeout).await?;
        let spec = *spec;
        let encoded = self
            .blocking(move || {
                let _held = held;
                decode::render(&bytes, &spec, decode::MAX_PIXELS, &probe)
            })
            .await?;
        if let Err(error) = self.put(&key, encoded).await {
            // 主存储上留着变体，下次调用会被 `exists` 短路，镜像就永远补不上。
            if matches!(error, ObjectStoreError::Mirror { .. }) {
                if let Err(cleanup) = self.bounded(self.store.delete(&key)).await {
                    tracing::warn!(error = %cleanup, "object_store: removing a variant whose mirror write failed failed");
                }
            }
            return Err(error);
        }
        Ok(key)
    }

    /// 等待受 `timeout` 约束；超时后 blocking 线程仍跑完这次解码，它占的额度随之归还，耗时由像素上限封顶。
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, ObjectStoreError> + Send + 'static,
    ) -> Result<T, ObjectStoreError> {
        match tokio::time::timeout(self.timeout, tokio::task::spawn_blocking(work)).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "object_store: image decoding panicked");
                Err(ObjectStoreError::InvalidImage)
            }
            Err(_) => Err(ObjectStoreError::TimedOut),
        }
    }
}
