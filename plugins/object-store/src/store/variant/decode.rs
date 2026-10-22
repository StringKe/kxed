//! 不可信图片字节的解码与缩略图编码，全部是同步 CPU 工作，由调用方放进 `spawn_blocking`。
//! 解码前先只读头部取宽高，宽、高与像素数超过上限时不解码，压缩比极高的小文件也展不开成巨大的像素缓冲。

use super::{Encoding, VariantSpec};
use crate::ObjectStoreError;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

/// 原图对象的字节上限，`head` 与读出后各核对一次。
pub(super) const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;
/// 原图单边与总像素上限：40 MP 覆盖常见相机与手机照片，RGBA8 解码后约 160 MiB。
pub(super) const MAX_SIDE: u32 = 16_384;
pub(super) const MAX_PIXELS: u64 = 40_000_000;
const JPEG_QUALITY: u8 = 85;

/// 头部给出的解码所需字节，供调用方在解码之前取读缓冲额度。
pub(super) struct Probe {
    pub(super) decoded_bytes: u64,
    pub(super) pixels: u64,
}

fn reader(bytes: &[u8], max_pixels: u64) -> Result<ImageReader<Cursor<&[u8]>>, ObjectStoreError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ObjectStoreError::InvalidImage)?;
    let side = u32::try_from(max_pixels).unwrap_or(u32::MAX).min(MAX_SIDE);
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    reader.limits(limits);
    Ok(reader)
}

fn decoder(bytes: &[u8], max_pixels: u64) -> Result<impl ImageDecoder + '_, ObjectStoreError> {
    let decoder = reader(bytes, max_pixels)?
        .into_decoder()
        .map_err(|_| ObjectStoreError::InvalidImage)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(ObjectStoreError::InvalidImage);
    }
    Ok(decoder)
}

pub(super) fn probe(bytes: &[u8], max_pixels: u64) -> Result<Probe, ObjectStoreError> {
    let decoder = decoder(bytes, max_pixels)?;
    let (width, height) = decoder.dimensions();
    Ok(Probe {
        decoded_bytes: decoder.total_bytes(),
        pixels: u64::from(width) * u64::from(height),
    })
}

/// 按 EXIF 方向转正后缩到 `spec` 的宽高之内（保持比例，不放大），再按 `spec` 的格式编码；动图只取第一帧。
pub(super) fn render(
    bytes: &[u8],
    spec: &VariantSpec,
    max_pixels: u64,
) -> Result<Vec<u8>, ObjectStoreError> {
    let mut decoder = decoder(bytes, max_pixels)?;
    let orientation = decoder
        .orientation()
        .map_err(|_| ObjectStoreError::InvalidImage)?;
    let mut image =
        DynamicImage::from_decoder(decoder).map_err(|_| ObjectStoreError::InvalidImage)?;
    image.apply_orientation(orientation);
    if image.width() > spec.width || image.height() > spec.height {
        image = image.thumbnail(spec.width, spec.height);
    }
    let mut out = Cursor::new(Vec::new());
    let written = match spec.encoding {
        Encoding::Png => image.write_to(&mut out, ImageFormat::Png),
        Encoding::Webp => image.write_to(&mut out, ImageFormat::WebP),
        Encoding::Jpeg => {
            image.write_with_encoder(JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))
        }
    };
    written.map_err(|_| ObjectStoreError::InvalidImage)?;
    Ok(out.into_inner())
}

#[cfg(feature = "fuzz")]
pub mod fuzz_entry {
    //! fuzz target `object_image_variant` 的入口：任意字节都不 panic，解码成功时产出的缩略图能被再次解码且在宽高之内。

    use super::{probe, render, VariantSpec};
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use std::io::Cursor;

    /// 像素上限远低于生产值，一轮 fuzz 不因合法的大图耗尽内存。
    const FUZZ_PIXELS: u64 = 1 << 16;

    pub fn image_variant(data: &[u8]) -> bool {
        if probe(data, FUZZ_PIXELS).is_err() {
            return false;
        }
        let spec = VariantSpec::png(16, 16);
        let Ok(encoded) = render(data, &spec, FUZZ_PIXELS) else {
            return false;
        };
        let thumbnail = image::load_from_memory_with_format(&encoded, ImageFormat::Png)
            .expect("the variant decodes");
        assert!(
            thumbnail.width() <= 16 && thumbnail.height() <= 16,
            "{}x{}",
            thumbnail.width(),
            thumbnail.height()
        );
        true
    }

    /// 2x2 的 PNG、JPEG、GIF 与 WebP。
    pub fn image_seeds() -> Vec<Vec<u8>> {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(2, 2, |x, y| {
            image::Rgba([x as u8 * 200, y as u8 * 200, 90, 255])
        }));
        [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ]
        .into_iter()
        .map(|format| {
            let mut out = Cursor::new(Vec::new());
            let source = if format == ImageFormat::Jpeg {
                DynamicImage::ImageRgb8(image.to_rgb8())
            } else {
                image.clone()
            };
            source.write_to(&mut out, format).expect("seed encodes");
            out.into_inner()
        })
        .collect()
    }
}
