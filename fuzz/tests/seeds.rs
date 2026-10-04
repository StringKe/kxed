use bytes::Bytes;
use std::path::PathBuf;

fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let frames = [
        ("orders.created", 1, &b""[..]),
        ("orders.created", u32::MAX, &b"{\"id\":7}"[..]),
    ];
    frames
        .into_iter()
        .map(|(identity, version, payload)| {
            (
                "event_frame",
                kxed_event::encode_event_frame(identity, version, &Bytes::from_static(payload))
                    .expect("seed fits")
                    .to_vec(),
            )
        })
        .collect()
}

/// `cargo xtask fuzz run` 设置 `KXED_FUZZ_SEED_DIR`，种子写成 `<dir>/<target>/seed-<n>` 作为初始语料。
#[test]
fn every_seed_decodes_and_is_written_to_the_requested_corpus() {
    let out = std::env::var_os("KXED_FUZZ_SEED_DIR").map(PathBuf::from);
    for (index, (target, bytes)) in seeds().into_iter().enumerate() {
        assert!(
            kxed_event::decode_event_frame(&Bytes::from(bytes.clone())).is_ok(),
            "{target} seed {index} must decode"
        );
        if let Some(dir) = &out {
            let dir = dir.join(target);
            std::fs::create_dir_all(&dir).expect("corpus directory");
            std::fs::write(dir.join(format!("seed-{index}")), &bytes).expect("seed file");
        }
    }
}
