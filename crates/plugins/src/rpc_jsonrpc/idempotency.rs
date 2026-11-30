//! JSON-RPC 2.0 批量调用的子幂等键派生：结合原始 HTTP `Idempotency-Key` 与批内序号，经确定性 SHA-256 生成短定长纯 ASCII 子键。

use std::fmt::Write as _;

const BATCH_DOMAIN: &[u8] = b"kxed.jsonrpc.batch.v1\0";
const BATCH_PREFIX: &str = "jrpc-batch:";

const INITIAL_STATE: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const ROUND_CONSTANTS: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// 为批量请求中的第 `index` 条子调用确定性派生独立子幂等键（固定 75 字节可见 ASCII，避免批内碰撞与超长截断）。
pub(crate) fn derive_batch_key(base_key: &str, index: usize) -> String {
    let mut material = Vec::with_capacity(BATCH_DOMAIN.len() + 8 + base_key.len() + 8);
    material.extend_from_slice(BATCH_DOMAIN);
    material.extend_from_slice(&(base_key.len() as u64).to_be_bytes());
    material.extend_from_slice(base_key.as_bytes());
    material.extend_from_slice(&(index as u64).to_be_bytes());

    let digest = sha256(&material);
    let mut derived = String::with_capacity(BATCH_PREFIX.len() + digest.len() * 2);
    derived.push_str(BATCH_PREFIX);
    for byte in digest {
        let _ = write!(&mut derived, "{byte:02x}");
    }
    derived
}

fn sha256(input: &[u8]) -> [u8; 32] {
    let mut state = INITIAL_STATE;
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let pad_zeros = (56 + 64 - ((input.len() + 1) % 64)) % 64;
    let mut padded = Vec::with_capacity(input.len() + 1 + pad_zeros + 8);
    padded.extend_from_slice(input);
    padded.push(0x80);
    padded.resize(padded.len() + pad_zeros, 0);
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        compress(&mut state, block);
    }

    let mut out = [0u8; 32];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }
    out
}

fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (slot, chunk) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
        *slot = u32::from_be_bytes(*chunk);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (round_k, word) in ROUND_CONSTANTS.into_iter().zip(w) {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(round_k)
            .wrapping_add(word);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::IdempotencyKeyHeader;

    fn hex(bytes: [u8; 32]) -> String {
        let mut out = String::with_capacity(64);
        for byte in bytes {
            let _ = write!(&mut out, "{byte:02x}");
        }
        out
    }

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            hex(sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn derived_batch_keys_are_deterministic_distinct_and_bounded_ascii() {
        let first_0 = derive_batch_key("batch-req-1", 0);
        let first_1 = derive_batch_key("batch-req-1", 1);
        let replay_0 = derive_batch_key("batch-req-1", 0);
        let other_base = derive_batch_key("batch-req-1:0", 1);

        assert_eq!(first_0, replay_0);
        assert_ne!(first_0, first_1);
        assert_ne!(first_0, other_base);
        assert_ne!(first_1, other_base);
        assert_eq!(first_0.len(), BATCH_PREFIX.len() + 64);
        assert!(IdempotencyKeyHeader::check_client_key(&first_0).is_ok());
        assert!(IdempotencyKeyHeader::check_client_key(&first_1).is_ok());

        let long_base = "k".repeat(512);
        let derived_long = derive_batch_key(&long_base, 31);
        assert_eq!(derived_long.len(), BATCH_PREFIX.len() + 64);
        assert!(IdempotencyKeyHeader::check_client_key(&derived_long).is_ok());
    }
}
