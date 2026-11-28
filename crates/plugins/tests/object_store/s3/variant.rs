use super::{harness, required, SERIAL};
use image::{DynamicImage, ImageFormat, RgbaImage};
use kxed_plugins::object_store::{ObjectPath as Path, ObjectStoreClient, VariantSpec};
use std::io::Cursor;

/// 与 `tests/integration/variant.rs` 同一结论：S3 上写出的变体按格式与尺寸读回，已存在时直接复用变体对象。
#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn image_variants_are_written_next_to_the_source_and_reused() {
    let _serial = SERIAL.lock().await;
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let source = Path::from("kxed-test/object-store/variant/photo.png");
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(RgbaImage::new(300, 150))
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    stores.put(&source, png.into_inner()).await.unwrap();
    let spec = VariantSpec::webp(100, 100);
    let key = stores.variant(&source, &spec).await.unwrap();
    assert_eq!(
        key.as_ref(),
        "kxed-test/object-store/variant/photo.png.variants/100x100.webp"
    );
    let bytes = stores.get(&key).await.unwrap();
    assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::WebP);
    let image = image::load_from_memory(&bytes).unwrap();
    assert_eq!((image.width(), image.height()), (100, 50));
    stores.delete(&source).await.unwrap();
    assert_eq!(stores.variant(&source, &spec).await.unwrap(), key);
    stores.delete(&key).await.unwrap();
    running.shutdown().await.unwrap();
}
