use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use object_store::path::Path;

use super::super::{
    MediaKind, ObjectStoreClient, VariantFit, VariantSpec, probe_image_dimensions, sniff_media,
};

fn sample_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let pixels = vec![120_u8; (width * height * 4) as usize];
    PngEncoder::new(&mut out)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

#[test]
fn sniff_media_identifies_magic_headers_and_image_dimensions() {
    let png = sample_png(32, 20);
    let probed = sniff_media(&png);
    assert_eq!(probed.mime, "image/png");
    assert_eq!(probed.kind, MediaKind::Image);
    assert_eq!(probed.dimensions, Some((32, 20)));
    assert_eq!(probe_image_dimensions(&png), Some((32, 20)));

    let pdf = sniff_media(b"%PDF-1.7\n...");
    assert_eq!(pdf.mime, "application/pdf");
    assert_eq!(pdf.kind, MediaKind::Document);
    assert_eq!(pdf.dimensions, None);

    let svg = sniff_media(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>");
    assert_eq!(svg.mime, "image/svg+xml");
    assert_eq!(svg.kind, MediaKind::Image);

    let zip = sniff_media(&[0x50, 0x4B, 0x03, 0x04, 0x14, 0x00]);
    assert_eq!(zip.mime, "application/zip");
    assert_eq!(zip.kind, MediaKind::Archive);
}

#[tokio::test]
async fn variant_supports_fit_cover_quality_and_singleflight_deduplication() {
    let client = ObjectStoreClient::memory();
    let src = Path::from("photos/hero.png");
    client.put(&src, sample_png(120, 60)).await.unwrap();

    let cover = VariantSpec::jpeg(40, 40)
        .with_fit(VariantFit::Cover)
        .with_quality(75);
    assert_eq!(cover.to_string(), "40x40-cover-q75.jpg");
    assert_eq!(VariantSpec::webp(80, 80).to_string(), "80x80.webp");

    let (r1, r2, r3) = tokio::join!(
        client.variant(&src, &cover),
        client.variant(&src, &cover),
        client.variant(&src, &cover),
    );
    let key = r1.unwrap();
    assert_eq!(key, r2.unwrap());
    assert_eq!(key, r3.unwrap());

    let bytes = client.get(&key).await.unwrap();
    let probed = sniff_media(&bytes);
    assert_eq!(probed.mime, "image/jpeg");
    assert_eq!(probed.dimensions, Some((40, 40)));
}

#[tokio::test]
async fn version_helpers_read_and_delete_matching_object() {
    let client = ObjectStoreClient::memory();
    let path = Path::from("docs/report.txt");
    let put_res = client.put(&path, "v1-body").await.unwrap();

    if let Some(version) = put_res.version.as_deref() {
        assert_eq!(
            client.get_version(&path, version).await.unwrap().as_ref(),
            b"v1-body"
        );
        let head = client.head_version(&path, version).await.unwrap();
        assert_eq!(head.size, 7);
        assert!(client.delete_version(&path, "wrong-version").await.is_err());
        client.delete_version(&path, version).await.unwrap();
    } else {
        client.delete_version(&path, "any").await.unwrap();
    }
    assert!(!client.exists(&path).await.unwrap());
}

#[cfg(feature = "object-store-s3")]
#[test]
fn s3_client_pool_caches_evicts_lru_and_invalidates_by_bucket() {
    use super::super::S3ClientPool;
    use crate::object_store::S3Config;

    let pool = S3ClientPool::new(2);
    let make = |bucket: &str| S3Config {
        bucket: bucket.to_owned(),
        region: "us-east-1".to_owned(),
        endpoint: "http://127.0.0.1:9000".to_owned(),
        allow_http: true,
        ..Default::default()
    };

    let b1 = make("bucket-a");
    let b2 = make("bucket-b");
    let b3 = make("bucket-c");

    pool.get_or_open(&b1).unwrap();
    pool.get_or_open(&b2).unwrap();
    assert_eq!(pool.len(), 2);

    // 命中 b1 刷新最近使用序，随后插入 b3 应淘汰 b2。
    pool.get_or_open(&b1).unwrap();
    pool.get_or_open(&b3).unwrap();
    assert_eq!(pool.len(), 2);
    assert_eq!(pool.invalidate_bucket("bucket-b"), 0);
    assert_eq!(pool.invalidate_bucket("bucket-a"), 1);
    assert_eq!(pool.len(), 1);
}
