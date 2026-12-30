//! QR 码数据编码、GF(256) Reed-Solomon 纠错码生成与分块交织（Version 1..=14，ECC L）。

/// `(总码字数, 每块数据码字数, 纠错码字/块, 组1块数, 组2块数)`，组2每块数据码字数为 `g1_data + 1`。
const VERSIONS_L: [(usize, usize, usize, usize, usize); 14] = [
    (26, 19, 7, 1, 0),
    (44, 34, 10, 1, 0),
    (70, 55, 15, 1, 0),
    (100, 80, 20, 1, 0),
    (134, 108, 26, 1, 0),
    (172, 68, 18, 2, 0),
    (196, 78, 20, 2, 0),
    (242, 97, 24, 2, 0),
    (292, 116, 30, 2, 0),
    (346, 68, 18, 2, 2),
    (404, 81, 20, 4, 0),
    (466, 92, 24, 2, 2),
    (532, 107, 26, 4, 0),
    (581, 115, 30, 3, 1),
];

pub(super) fn encode_data(data: &[u8]) -> Option<(usize, Vec<u8>)> {
    let version = select_version(data.len())?;
    let (_, g1_data, ec_per_block, g1_blocks, g2_blocks) = VERSIONS_L[version - 1];
    let total_data = g1_blocks * g1_data + g2_blocks * (g1_data + 1);
    let codewords = build_codewords(version, data, total_data);
    let interleaved = interleave(&codewords, g1_data, ec_per_block, g1_blocks, g2_blocks);
    Some((version, interleaved))
}

fn select_version(len: usize) -> Option<usize> {
    for (idx, &(_, g1_data, _, g1_blocks, g2_blocks)) in VERSIONS_L.iter().enumerate() {
        let version = idx + 1;
        let data_cap = g1_blocks * g1_data + g2_blocks * (g1_data + 1);
        let count_bits = if version <= 9 { 8 } else { 16 };
        if 4 + count_bits + len * 8 <= data_cap * 8 {
            return Some(version);
        }
    }
    None
}

fn build_codewords(version: usize, data: &[u8], total_data: usize) -> Vec<u8> {
    let mut bits = Vec::with_capacity(total_data * 8);
    push_bits(&mut bits, 0b0100, 4);
    let count_bits = if version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, data.len() as u32, count_bits);
    for &byte in data {
        push_bits(&mut bits, u32::from(byte), 8);
    }
    let cap_bits = total_data * 8;
    bits.resize(bits.len() + 4.min(cap_bits - bits.len()), false);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = Vec::with_capacity(total_data);
    for chunk in bits.as_chunks::<8>().0 {
        let byte = chunk
            .iter()
            .fold(0u8, |acc, &bit| (acc << 1) | u8::from(bit));
        out.push(byte);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pad_idx = 0;
    while out.len() < total_data {
        out.push(pads[pad_idx & 1]);
        pad_idx += 1;
    }
    out
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

fn interleave(
    data: &[u8],
    g1_data: usize,
    ec_len: usize,
    g1_blocks: usize,
    g2_blocks: usize,
) -> Vec<u8> {
    let mut data_blocks = Vec::with_capacity(g1_blocks + g2_blocks);
    let mut ec_blocks = Vec::with_capacity(g1_blocks + g2_blocks);
    let generator = rs_generator(ec_len);
    let mut offset = 0;
    for b in 0..(g1_blocks + g2_blocks) {
        let len = if b < g1_blocks { g1_data } else { g1_data + 1 };
        let slice = &data[offset..offset + len];
        offset += len;
        ec_blocks.push(rs_remainder(slice, &generator));
        data_blocks.push(slice);
    }
    let max_data = if g2_blocks > 0 { g1_data + 1 } else { g1_data };
    let mut out = Vec::with_capacity(data.len() + (g1_blocks + g2_blocks) * ec_len);
    for i in 0..max_data {
        for block in &data_blocks {
            if i < block.len() {
                out.push(block[i]);
            }
        }
    }
    for i in 0..ec_len {
        for block in &ec_blocks {
            out.push(block[i]);
        }
    }
    out
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    while b > 0 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for i in 0..degree {
            poly[i] = gf_mul(poly[i], root);
            if i + 1 < degree {
                poly[i] ^= poly[i + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; generator.len()];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[generator.len() - 1] = 0;
        for (r, &g) in rem.iter_mut().zip(generator.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}
