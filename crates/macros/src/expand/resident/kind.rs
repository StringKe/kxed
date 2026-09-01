//! 自动派生 `Resident::KIND` 的 token 生成：`module_path!()` 只在 consumer
//! 编译期可求值，proc-macro 进程看不到它，所以把算法（与 `kxed-task` 的
//! `kind_of` 同源）当源码嵌入展开结果，由 consumer 自己在 const 上下文求值。

use quote::quote;

/// 生成 `{ ... 内联算法 ... kind_of(identity) }` 表达式；`identity` 是
/// `concat!(module_path!(), "::", stringify!(Type))` 这样的 token。
pub(crate) fn embedded_kind_of(identity: &proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    quote! {
        {
            const fn round(accumulator: u64, lane: u64) -> u64 {
                accumulator
                    .wrapping_add(lane.wrapping_mul(14_029_467_366_897_019_727))
                    .rotate_left(31)
                    .wrapping_mul(11_400_714_785_074_694_791)
            }
            const fn merge_round(hash: u64, value: u64) -> u64 {
                (hash ^ round(0, value))
                    .wrapping_mul(11_400_714_785_074_694_791)
                    .wrapping_add(9_650_029_242_287_828_579)
            }
            const fn read_u64(bytes: &[u8], offset: usize) -> u64 {
                (bytes[offset] as u64)
                    | (bytes[offset + 1] as u64) << 8
                    | (bytes[offset + 2] as u64) << 16
                    | (bytes[offset + 3] as u64) << 24
                    | (bytes[offset + 4] as u64) << 32
                    | (bytes[offset + 5] as u64) << 40
                    | (bytes[offset + 6] as u64) << 48
                    | (bytes[offset + 7] as u64) << 56
            }
            const fn read_u32(bytes: &[u8], offset: usize) -> u32 {
                (bytes[offset] as u32)
                    | (bytes[offset + 1] as u32) << 8
                    | (bytes[offset + 2] as u32) << 16
                    | (bytes[offset + 3] as u32) << 24
            }
            const fn avalanche(mut hash: u64) -> u64 {
                hash ^= hash >> 33;
                hash = hash.wrapping_mul(14_029_467_366_897_019_727);
                hash ^= hash >> 29;
                hash = hash.wrapping_mul(1_609_587_929_392_839_161);
                hash ^ (hash >> 32)
            }
            const fn long_prefix(bytes: &[u8]) -> (u64, usize) {
                let mut v1 = 11_400_714_785_074_694_791u64.wrapping_add(14_029_467_366_897_019_727);
                let mut v2 = 14_029_467_366_897_019_727u64;
                let mut v3 = 0u64;
                let mut v4 = 0u64.wrapping_sub(11_400_714_785_074_694_791);
                let mut offset = 0;
                while offset <= bytes.len() - 32 {
                    v1 = round(v1, read_u64(bytes, offset));
                    v2 = round(v2, read_u64(bytes, offset + 8));
                    v3 = round(v3, read_u64(bytes, offset + 16));
                    v4 = round(v4, read_u64(bytes, offset + 24));
                    offset += 32;
                }
                let mut hash = v1
                    .rotate_left(1)
                    .wrapping_add(v2.rotate_left(7))
                    .wrapping_add(v3.rotate_left(12))
                    .wrapping_add(v4.rotate_left(18));
                hash = merge_round(hash, v1);
                hash = merge_round(hash, v2);
                hash = merge_round(hash, v3);
                hash = merge_round(hash, v4);
                (hash, offset)
            }
            const fn xxhash64(bytes: &[u8]) -> u64 {
                let len = bytes.len();
                let (mut hash, mut offset) = if len >= 32 {
                    long_prefix(bytes)
                } else {
                    (2_870_177_450_012_600_261u64, 0)
                };
                hash = hash.wrapping_add(len as u64);
                while offset + 8 <= len {
                    hash ^= round(0, read_u64(bytes, offset));
                    hash = hash
                        .rotate_left(27)
                        .wrapping_mul(11_400_714_785_074_694_791)
                        .wrapping_add(9_650_029_242_287_828_579);
                    offset += 8;
                }
                if offset + 4 <= len {
                    hash ^= (read_u32(bytes, offset) as u64).wrapping_mul(11_400_714_785_074_694_791);
                    hash = hash
                        .rotate_left(23)
                        .wrapping_mul(14_029_467_366_897_019_727)
                        .wrapping_add(1_609_587_929_392_839_161);
                    offset += 4;
                }
                while offset < len {
                    hash ^= (bytes[offset] as u64).wrapping_mul(2_870_177_450_012_600_261);
                    hash = hash.rotate_left(11).wrapping_mul(11_400_714_785_074_694_791);
                    offset += 1;
                }
                avalanche(hash)
            }
            const fn kind_of(identity: &str) -> u16 {
                let mut kind = xxhash64(identity.as_bytes()) as u16;
                // 31 只是尽量避开保留段的启发式下限，权威校验在 ResidentDecl::validate。
                if kind <= 31u16 {
                    kind = kind.wrapping_add(32u16);
                }
                kind
            }
            kind_of(#identity)
        }
    }
}
