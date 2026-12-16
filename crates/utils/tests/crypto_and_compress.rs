use flate2::write::{DeflateEncoder, GzEncoder};
use flate2::Compression;
use kxed_utils::codec::{gunzip_bounded, inflate_bounded, CompressionError};
use std::io::Write;

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(input).expect("write gzip");
    encoder.finish().expect("finish gzip")
}

fn deflate_bytes(input: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(input).expect("write deflate");
    encoder.finish().expect("finish deflate")
}

#[test]
fn gunzip_bounded_handles_valid_empty_exact_limit_and_zip_bomb() {
    let payload = b"hello kxed bounded gunzip payload";
    let gz = gzip_bytes(payload);
    assert_eq!(gunzip_bounded(&gz, payload.len()).expect("exact"), payload);
    assert_eq!(
        gunzip_bounded(&gz, payload.len() + 100).expect("under limit"),
        payload
    );
    assert_eq!(
        gunzip_bounded(&gz, payload.len() - 1),
        Err(CompressionError::LimitExceeded {
            limit: payload.len() - 1
        })
    );

    let empty_gz = gzip_bytes(b"");
    assert_eq!(gunzip_bounded(&empty_gz, 0).expect("empty at 0"), b"");
    assert_eq!(
        gunzip_bounded(&gzip_bytes(b"x"), 0),
        Err(CompressionError::LimitExceeded { limit: 0 })
    );

    // 4 MiB 全零高压缩比载荷，只允许解压 1 KiB：必须立即拒绝而不放大内存。
    let bomb = gzip_bytes(&vec![0u8; 4 * 1024 * 1024]);
    assert!(bomb.len() < 16 * 1024);
    assert_eq!(
        gunzip_bounded(&bomb, 1024),
        Err(CompressionError::LimitExceeded { limit: 1024 })
    );
}

#[test]
fn gunzip_bounded_rejects_empty_corrupted_truncated_and_trailing_bytes() {
    assert!(matches!(
        gunzip_bounded(b"", 64),
        Err(CompressionError::InvalidData(_))
    ));
    assert!(matches!(
        gunzip_bounded(b"not gzip", 64),
        Err(CompressionError::InvalidData(_))
    ));

    let gz = gzip_bytes(b"integrity-check");
    assert!(matches!(
        gunzip_bounded(&gz[..gz.len() - 2], 64),
        Err(CompressionError::InvalidData(_))
    ));

    let mut bad_crc = gz.clone();
    let crc_offset = bad_crc.len() - 8;
    bad_crc[crc_offset] ^= 0xff;
    assert!(matches!(
        gunzip_bounded(&bad_crc, 64),
        Err(CompressionError::InvalidData(_))
    ));

    let mut with_trailing = gz;
    with_trailing.extend_from_slice(b"junk");
    assert!(matches!(
        gunzip_bounded(&with_trailing, 64),
        Err(CompressionError::InvalidData(_))
    ));
}

#[test]
fn inflate_bounded_handles_exact_limit_bomb_and_invalid_streams() {
    let payload = b"raw rfc 1951 deflate stream";
    let deflated = deflate_bytes(payload);
    assert_eq!(
        inflate_bounded(&deflated, payload.len()).expect("exact"),
        payload
    );
    assert_eq!(
        inflate_bounded(&deflated, payload.len() - 1),
        Err(CompressionError::LimitExceeded {
            limit: payload.len() - 1
        })
    );

    let empty_deflated = deflate_bytes(b"");
    assert_eq!(
        inflate_bounded(&empty_deflated, 0).expect("empty deflate"),
        b""
    );

    let bomb = deflate_bytes(&vec![b'A'; 4 * 1024 * 1024]);
    assert_eq!(
        inflate_bounded(&bomb, 512),
        Err(CompressionError::LimitExceeded { limit: 512 })
    );

    assert!(matches!(
        inflate_bounded(b"", 64),
        Err(CompressionError::InvalidData(_))
    ));
    let mut with_trailing = deflated;
    with_trailing.extend_from_slice(b"extra");
    assert!(matches!(
        inflate_bounded(&with_trailing, 64),
        Err(CompressionError::InvalidData(_))
    ));
}

#[cfg(feature = "crypto")]
#[test]
fn sha256_hasher_streams_chunks_matches_oneshot_and_supports_reset_and_write() {
    use kxed_utils::crypto::{sha256_bytes, sha256_hex, Sha256Hasher};

    let mut hasher = Sha256Hasher::new();
    hasher.update(b"hello ");
    hasher.update(b"streaming ");
    hasher.update(b"sha256");

    let cloned = hasher.clone();
    assert_eq!(hasher.finalize(), sha256_bytes(b"hello streaming sha256"));
    assert_eq!(
        cloned.finalize_hex(),
        sha256_hex(b"hello streaming sha256")
    );

    let mut writer = Sha256Hasher::default();
    write!(writer, "part-1:{}", 42).expect("write into hasher");
    writer.flush().expect("flush");
    let first = writer.finalize_hex_reset();
    assert_eq!(first, sha256_hex(b"part-1:42"));

    assert_eq!(writer.finalize_reset(), sha256_bytes(b""));
    assert_eq!(format!("{writer:?}"), "Sha256Hasher(..)");
}
