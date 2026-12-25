//! 图片变体：缩到宽高之内且保持比例、按指定格式编码、已存在时直接复用变体对象、非图片与超限图片 422、解码占读缓冲额度。

use image::{DynamicImage, ImageFormat, RgbaImage};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, CallFailure};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{
    ObjectStoreClient, ObjectStoreError, ObjectStorePlugin, VariantSpec,
};
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

/// 额度被占满时等额度的上限，远小于缺省的 10s。
const SHORT_WAIT: Duration = Duration::from_millis(200);
const MIB: usize = 1024 * 1024;

async fn published(read_buffer: u64) -> (RunningPluginHarness, Arc<ObjectStoreClient>) {
    let running = PluginHarness::new()
        .plugin(ObjectStorePlugin::memory().with_read_buffer_bytes(read_buffer))
        .boot()
        .await
        .unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    (running, stores)
}

fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 120, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

async fn decoded(stores: &ObjectStoreClient, key: &Path) -> (ImageFormat, DynamicImage) {
    let bytes = stores.get(key).await.unwrap();
    let format = image::guess_format(&bytes).unwrap();
    (format, image::load_from_memory(&bytes).unwrap())
}

fn assert_invalid_image(error: ObjectStoreError) {
    assert!(matches!(error, ObjectStoreError::InvalidImage), "{error:?}");
    assert_eq!(CallFailure::code(&error), "object_store_invalid_image");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response.code(), Some("object_store_invalid_image"));
}

/// 400x200 的原图缩进 100x100 得到 100x50；框比原图大时保持原尺寸，不放大。
#[tokio::test]
async fn a_variant_fits_inside_the_box_keeping_the_aspect_ratio_without_upscaling() {
    let (mut running, stores) = published(256 * MIB as u64).await;
    let source = Path::from("photos/landscape");
    stores
        .put(&source, encoded(400, 200, ImageFormat::Png))
        .await
        .unwrap();
    let small = stores
        .variant(&source, &VariantSpec::png(100, 100))
        .await
        .unwrap();
    assert_eq!(small.as_ref(), "photos/landscape.variants/100x100.png");
    let (_, image) = decoded(&stores, &small).await;
    assert_eq!((image.width(), image.height()), (100, 50));
    let large = stores
        .variant(&source, &VariantSpec::png(1000, 1000))
        .await
        .unwrap();
    let (_, image) = decoded(&stores, &large).await;
    assert_eq!((image.width(), image.height()), (400, 200));
    running.shutdown().await.unwrap();
}

/// 输入是 PNG、JPEG、GIF 或 WebP 都能读；输出按 `VariantSpec` 的格式编码，`mime` 与内容一致，key 的扩展名随格式。
#[tokio::test]
async fn variants_are_encoded_in_the_requested_format_from_every_supported_input() {
    let (mut running, stores) = published(256 * MIB as u64).await;
    let outputs = [
        (
            VariantSpec::png(32, 32),
            ImageFormat::Png,
            "image/png",
            "32x32.png",
        ),
        (
            VariantSpec::jpeg(32, 32),
            ImageFormat::Jpeg,
            "image/jpeg",
            "32x32.jpg",
        ),
        (
            VariantSpec::webp(32, 32),
            ImageFormat::WebP,
            "image/webp",
            "32x32.webp",
        ),
    ];
    for (index, input) in [ImageFormat::Png, ImageFormat::Gif, ImageFormat::WebP]
        .into_iter()
        .enumerate()
    {
        let source = Path::from(format!("uploads/{index}"));
        stores.put(&source, encoded(64, 64, input)).await.unwrap();
        for (spec, format, mime, segment) in outputs {
            let key = stores.variant(&source, &spec).await.unwrap();
            assert_eq!(key.as_ref(), format!("uploads/{index}.variants/{segment}"));
            assert_eq!(spec.mime(), mime);
            let (written, image) = decoded(&stores, &key).await;
            assert_eq!(written, format, "{input:?} -> {spec}");
            assert_eq!((image.width(), image.height()), (32, 32));
        }
    }
    let rgb = DynamicImage::ImageRgba8(RgbaImage::new(48, 24)).to_rgb8();
    let mut jpeg = Cursor::new(Vec::new());
    rgb.write_to(&mut jpeg, ImageFormat::Jpeg).unwrap();
    let source = Path::from("uploads/photo");
    stores.put(&source, jpeg.into_inner()).await.unwrap();
    let key = stores
        .variant(&source, &VariantSpec::webp(12, 12))
        .await
        .unwrap();
    let (written, image) = decoded(&stores, &key).await;
    assert_eq!(
        (written, image.width(), image.height()),
        (ImageFormat::WebP, 12, 6)
    );
    running.shutdown().await.unwrap();
}

/// 变体已存在时直接返回同一个 key：原图删掉之后再要同一个变体照样成功，内容不变；换一个规格才需要原图。
#[tokio::test]
async fn an_existing_variant_is_returned_without_reading_the_source_again() {
    let (mut running, stores) = published(256 * MIB as u64).await;
    let source = Path::from("avatars/42");
    stores
        .put(&source, encoded(80, 80, ImageFormat::Png))
        .await
        .unwrap();
    let spec = VariantSpec::webp(40, 40);
    let first = stores.variant(&source, &spec).await.unwrap();
    let written = stores.get(&first).await.unwrap();
    stores.delete(&source).await.unwrap();
    let again = stores.variant(&source, &spec).await.unwrap();
    assert_eq!(again, first);
    assert_eq!(stores.get(&again).await.unwrap(), written);
    let other = stores.variant(&source, &VariantSpec::webp(20, 20)).await;
    let error = other.expect_err("a new spec reads the deleted source");
    assert!(error.is_not_found(), "{error:?}");
    running.shutdown().await.unwrap();
}

/// 文本、截断的 PNG 与头部声明 65535x65535 的 GIF（几十字节展开成 16 GiB 像素）都是 422，不写变体。
#[tokio::test]
async fn non_images_broken_images_and_decompression_bombs_are_unprocessable() {
    let (mut running, stores) = published(256 * MIB as u64).await;
    let png = encoded(64, 64, ImageFormat::Png);
    let mut bomb = encoded(1, 1, ImageFormat::Gif);
    bomb[6..10].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    let inputs = [
        ("notes.txt", b"plain text, not an image".to_vec()),
        ("broken.png", png[..png.len() / 2].to_vec()),
        ("bomb.gif", bomb),
    ];
    for (name, bytes) in inputs {
        let source = Path::from(format!("uploads/{name}"));
        stores.put(&source, bytes).await.unwrap();
        let spec = VariantSpec::png(16, 16);
        let error = stores.variant(&source, &spec).await.expect_err(name);
        assert_invalid_image(error);
        let key = Path::from(format!("uploads/{name}.variants/{spec}"));
        assert!(!stores.exists(&key).await.unwrap(), "{name}");
    }
    running.shutdown().await.unwrap();
}

/// 两张原图同时生成变体：探测各占约 4 MiB，解码要的额度单张放得下、两张合计超过 9 MiB 预算。两者都成功而不是一张等到 `timeout` 得到 `Busy`，之后额度全部归还，下载照常拿到额度。
#[tokio::test]
async fn concurrent_large_variants_do_not_wait_on_each_other() {
    let (mut running, stores) = published(9 * MIB as u64).await;
    let (first, second) = (Path::from("photos/a"), Path::from("photos/b"));
    for source in [&first, &second] {
        let png = DynamicImage::ImageRgba8(RgbaImage::new(600, 600));
        let mut out = Cursor::new(Vec::new());
        png.write_to(&mut out, ImageFormat::Png).unwrap();
        stores.put(source, out.into_inner()).await.unwrap();
    }
    let video = Path::from("exports/clip.mp4");
    stores.put(&video, vec![7u8; 64 * 1024]).await.unwrap();
    let spec = VariantSpec::png(8, 8);
    let (a, b) = tokio::join!(
        stores.variant(&first, &spec),
        stores.variant(&second, &spec)
    );
    a.unwrap();
    b.unwrap();
    let download = stores
        .download(&video, "clip.mp4", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(download.status(), StatusCode::OK);
    running.shutdown().await.unwrap();
}

/// 一个下载占满整个读缓冲额度时，变体在等额度的 `timeout` 内拿不到，返回 `Busy`；下载结束后照常生成。
#[tokio::test]
async fn decoding_waits_for_the_read_buffer_budget() {
    let (mut running, stores) = published(MIB as u64).await;
    let video = Path::from("exports/video.mp4");
    stores.put(&video, vec![7u8; 3 * MIB]).await.unwrap();
    let source = Path::from("avatars/7");
    stores
        .put(&source, encoded(64, 64, ImageFormat::Png))
        .await
        .unwrap();
    let impatient = (*stores).clone().with_timeout(SHORT_WAIT);
    let download = stores
        .download(&video, "video.mp4", &HeaderMap::new())
        .await
        .unwrap();
    let error = impatient
        .variant(&source, &VariantSpec::png(8, 8))
        .await
        .expect_err("the download holds the budget");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    drop(download);
    let key = stores
        .variant(&source, &VariantSpec::png(8, 8))
        .await
        .unwrap();
    assert!(stores.exists(&key).await.unwrap());
    running.shutdown().await.unwrap();
}
