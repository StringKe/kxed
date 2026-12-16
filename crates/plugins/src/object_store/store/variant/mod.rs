//! 上传图片的变体：[`ObjectStoreClient::variant`] 读出原图、生成缩略图并经 Singleflight 合并同 key 并发生成。
//! 原图字节、解码缓冲与缩略图都占读缓冲额度，解码在 blocking 线程上进行。

mod decode;

#[cfg(feature = "fuzz")]
pub use decode::fuzz_entry;

use super::{ObjectStoreClient, ObjectStoreError};
use object_store::path::Path;
use object_store::ObjectStoreExt;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// 变体的单边上限，[`VariantSpec`] 的构造器把宽高截到 `1..=4096`。
const MAX_VARIANT_SIDE: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Encoding {
    Png,
    Jpeg,
    Webp,
}

/// 缩略图缩放裁切模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VariantFit {
    /// 保持原图比例缩放至目标宽高之内，不放大、不裁切（默认）。
    #[default]
    Contain,
    /// 等比铺满目标宽高并居中裁切超出部分，输出精确尺寸。
    Cover,
}

/// 变体的宽高、缩放模式、质量与输出格式；默认 `Contain` 的 `Display` 为 `<w>x<h>.<ext>`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VariantSpec {
    width: u32,
    height: u32,
    encoding: Encoding,
    fit: VariantFit,
    quality: Option<u8>,
}

impl VariantSpec {
    fn new(width: u32, height: u32, encoding: Encoding) -> Self {
        Self {
            width: width.clamp(1, MAX_VARIANT_SIDE),
            height: height.clamp(1, MAX_VARIANT_SIDE),
            encoding,
            fit: VariantFit::Contain,
            quality: None,
        }
    }

    pub fn png(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Png)
    }

    /// 默认质量 85；原图的透明通道被去掉。
    pub fn jpeg(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Jpeg)
    }

    /// WebP 输出；可用 [`Self::with_quality`] 声明目标质量档位。
    pub fn webp(width: u32, height: u32) -> Self {
        Self::new(width, height, Encoding::Webp)
    }

    /// 设置缩放裁切模式（[`VariantFit::Contain`] 或 [`VariantFit::Cover`]）。
    #[must_use]
    pub fn with_fit(mut self, fit: VariantFit) -> Self {
        self.fit = fit;
        self
    }

    /// 设置编码质量（裁剪到 `1..=100`）；JPEG 按该质量编码，WebP 保留在变体键中并按纯 Rust 编码器输出。
    #[must_use]
    pub fn with_quality(mut self, quality: u8) -> Self {
        self.quality = Some(quality.clamp(1, 100));
        self
    }

    pub fn fit(&self) -> VariantFit {
        self.fit
    }

    pub fn quality(&self) -> Option<u8> {
        self.quality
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
        write!(formatter, "{}x{}", self.width, self.height)?;
        if self.fit == VariantFit::Cover {
            formatter.write_str("-cover")?;
        }
        if let Some(quality) = self.quality {
            write!(formatter, "-q{quality}")?;
        }
        write!(formatter, ".{}", self.extension())
    }
}

pub(super) type VariantFlights = Arc<Mutex<HashMap<String, Arc<Notify>>>>;

struct FlightGuard {
    flights: VariantFlights,
    key: String,
    notify: Arc<Notify>,
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        self.flights
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
        self.notify.notify_waiters();
    }
}

impl ObjectStoreClient {
    /// 按 `spec` 为图片 `path` 生成缩略图，写到 `<path>.variants/<spec>` 并返回这个 key；
    /// 同一 key 的并发调用经 Singleflight 合并为一次生成，变体已存在时直接返回。
    pub async fn variant(&self, path: &Path, spec: &VariantSpec) -> Result<Path, ObjectStoreError> {
        let key = Path::parse(format!("{path}.variants/{spec}"))
            .map_err(|error| ObjectStoreError::Store(error.into()))?;
        if self.exists(&key).await? {
            return Ok(key);
        }

        let flight_key = key.to_string();
        loop {
            let existing = {
                let mut flights = self
                    .variant_flights
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(notify) = flights.get(&flight_key) {
                    Some(Arc::clone(notify))
                } else {
                    let notify = Arc::new(Notify::new());
                    flights.insert(flight_key.clone(), Arc::clone(&notify));
                    None
                }
            };

            if let Some(notify) = existing {
                tokio::time::timeout(self.timeout, notify.notified())
                    .await
                    .map_err(|_| ObjectStoreError::TimedOut)?;
                if self.exists(&key).await? {
                    return Ok(key);
                }
                continue;
            }

            let notify = self
                .variant_flights
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&flight_key)
                .cloned()
                .unwrap_or_else(|| Arc::new(Notify::new()));
            let _guard = FlightGuard {
                flights: Arc::clone(&self.variant_flights),
                key: flight_key,
                notify,
            };
            if self.exists(&key).await? {
                return Ok(key);
            }
            return self.generate_variant(path, &key, spec).await;
        }
    }

    async fn generate_variant(
        &self,
        path: &Path,
        key: &Path,
        spec: &VariantSpec,
    ) -> Result<Path, ObjectStoreError> {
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
        drop(held);
        let held = self.read_budget.reserve(needed, self.timeout).await?;
        let spec = *spec;
        let encoded = self
            .blocking(move || {
                let _held = held;
                decode::render(&bytes, &spec, decode::MAX_PIXELS, &probe)
            })
            .await?;
        if let Err(error) = self.put(key, encoded).await {
            if matches!(error, ObjectStoreError::Mirror { .. }) {
                if let Err(cleanup) = self.bounded(self.store.delete(key)).await {
                    tracing::warn!(error = %cleanup, "object_store: removing a variant whose mirror write failed failed");
                }
            }
            return Err(error);
        }
        Ok(key.clone())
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
