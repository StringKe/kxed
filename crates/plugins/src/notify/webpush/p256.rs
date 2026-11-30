//! NIST P-256 基点标量乘：在仅提供 32 字节原始私钥或无公钥 PKCS#8 时推导 65 字节未压缩公钥，随后仍交由 `ring` 做二次一致性核验。

use super::WebPushError;

type FieldElement = [u64; 4];

const P: FieldElement = [
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];
const N: FieldElement = [
    0xf3b9_cac2_fc63_2551,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];
#[cfg(test)]
const B_RAW: FieldElement = [
    0x3bce_3c3e_27d2_604b,
    0x651d_06b0_cc53_b0f6,
    0xb3eb_bd55_7698_86bc,
    0x5ac6_35d8_aa3a_93e7,
];
const GX_RAW: FieldElement = [
    0xf4a1_3945_d898_c296,
    0x7703_7d81_2deb_33a0,
    0xf8bc_e6e5_63a4_40f2,
    0x6b17_d1f2_e12c_4247,
];
const GY_RAW: FieldElement = [
    0xcbb6_4068_37bf_51f5,
    0x2bce_3357_6b31_5ece,
    0x8ee7_eb4a_7c0f_9e16,
    0x4fe3_42e2_fe1a_7f9b,
];
/// Montgomery `R = 2^256 mod p`，同时也是 1 在 Montgomery 域里的表示。
const R: FieldElement = [
    0x0000_0000_0000_0001,
    0xffff_ffff_0000_0000,
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_fffe,
];
const R2: FieldElement = compute_r2();
const P_MINUS_2_BE: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfd,
];

const fn compute_r2() -> FieldElement {
    let mut value = R;
    let mut step = 0;
    while step < 256 {
        value = fe_add(value, value);
        step += 1;
    }
    value
}

const fn ge(left: FieldElement, right: FieldElement) -> bool {
    let mut index = 4;
    while index > 0 {
        index -= 1;
        if left[index] != right[index] {
            return left[index] > right[index];
        }
    }
    true
}

const fn sub_raw(left: FieldElement, right: FieldElement) -> (FieldElement, bool) {
    let mut out = [0u64; 4];
    let mut borrow = false;
    let mut index = 0;
    while index < 4 {
        let (diff, b1) = left[index].overflowing_sub(right[index]);
        let (diff, b2) = diff.overflowing_sub(borrow as u64);
        out[index] = diff;
        borrow = b1 || b2;
        index += 1;
    }
    (out, borrow)
}

const fn add_raw(left: FieldElement, right: FieldElement) -> (FieldElement, bool) {
    let mut out = [0u64; 4];
    let mut carry = false;
    let mut index = 0;
    while index < 4 {
        let (sum, c1) = left[index].overflowing_add(right[index]);
        let (sum, c2) = sum.overflowing_add(carry as u64);
        out[index] = sum;
        carry = c1 || c2;
        index += 1;
    }
    (out, carry)
}

const fn fe_add(left: FieldElement, right: FieldElement) -> FieldElement {
    let (sum, carry) = add_raw(left, right);
    if carry || ge(sum, P) {
        sub_raw(sum, P).0
    } else {
        sum
    }
}

const fn fe_sub(left: FieldElement, right: FieldElement) -> FieldElement {
    let (diff, borrow) = sub_raw(left, right);
    if borrow {
        add_raw(diff, P).0
    } else {
        diff
    }
}

/// P-256 的 `-p^{-1} mod 2^64` 恰好为 1，CIOS Montgomery 约减每轮直接取 `t[0]`。
fn mont_mul(left: FieldElement, right: FieldElement) -> FieldElement {
    let mut acc = [0u64; 5];
    for limb in left {
        let mut carry = 0u128;
        for (slot, rhs) in acc.iter_mut().take(4).zip(right) {
            let prod = u128::from(limb) * u128::from(rhs) + u128::from(*slot) + carry;
            *slot = prod as u64;
            carry = prod >> 64;
        }
        let sum = u128::from(acc[4]) + carry;
        acc[4] = sum as u64;
        let overflow = (sum >> 64) as u64;

        let factor = acc[0];
        let mut carry = (u128::from(factor) * u128::from(P[0]) + u128::from(acc[0])) >> 64;
        for j in 1..4 {
            let prod = u128::from(factor) * u128::from(P[j]) + u128::from(acc[j]) + carry;
            acc[j - 1] = prod as u64;
            carry = prod >> 64;
        }
        let sum = u128::from(acc[4]) + carry;
        acc[3] = sum as u64;
        acc[4] = overflow + (sum >> 64) as u64;
    }
    let out = [acc[0], acc[1], acc[2], acc[3]];
    if acc[4] != 0 || ge(out, P) {
        sub_raw(out, P).0
    } else {
        out
    }
}

fn to_mont(value: FieldElement) -> FieldElement {
    mont_mul(value, R2)
}

fn from_mont(value: FieldElement) -> FieldElement {
    mont_mul(value, [1, 0, 0, 0])
}

fn fe_square(value: FieldElement) -> FieldElement {
    mont_mul(value, value)
}

fn fe_inv(value: FieldElement) -> FieldElement {
    let mut result = R;
    for byte in P_MINUS_2_BE {
        for bit in (0..8).rev() {
            result = fe_square(result);
            if (byte >> bit) & 1 == 1 {
                result = mont_mul(result, value);
            }
        }
    }
    result
}

fn from_be_bytes(bytes: &[u8; 32]) -> FieldElement {
    let mut out = [0u64; 4];
    for (index, chunk) in bytes.as_chunks::<8>().0.iter().enumerate() {
        out[3 - index] = u64::from_be_bytes(*chunk);
    }
    out
}

fn to_be_bytes(value: FieldElement) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (index, limb) in value.iter().rev().enumerate() {
        out[index * 8..(index + 1) * 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

#[derive(Clone, Copy)]
struct JacobianPoint {
    x: FieldElement,
    y: FieldElement,
    z: FieldElement,
}

impl JacobianPoint {
    const INFINITY: Self = Self {
        x: [0; 4],
        y: [0; 4],
        z: [0; 4],
    };

    fn is_infinity(&self) -> bool {
        self.z == [0; 4]
    }

    fn double(&self) -> Self {
        if self.is_infinity() || self.y == [0; 4] {
            return Self::INFINITY;
        }
        let delta = fe_square(self.z);
        let gamma = fe_square(self.y);
        let beta = mont_mul(self.x, gamma);
        let prod = mont_mul(fe_sub(self.x, delta), fe_add(self.x, delta));
        let alpha = fe_add(fe_add(prod, prod), prod);

        let four_beta = fe_add(fe_add(beta, beta), fe_add(beta, beta));
        let x3 = fe_sub(fe_square(alpha), fe_add(four_beta, four_beta));
        let z3 = fe_sub(fe_sub(fe_square(fe_add(self.y, self.z)), gamma), delta);
        let gamma_sq = fe_square(gamma);
        let four_gsq = fe_add(fe_add(gamma_sq, gamma_sq), fe_add(gamma_sq, gamma_sq));
        let y3 = fe_sub(
            mont_mul(alpha, fe_sub(four_beta, x3)),
            fe_add(four_gsq, four_gsq),
        );
        Self {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    fn add(&self, other: &Self) -> Self {
        if self.is_infinity() {
            return *other;
        }
        if other.is_infinity() {
            return *self;
        }
        let z1z1 = fe_square(self.z);
        let z2z2 = fe_square(other.z);
        let u1 = mont_mul(self.x, z2z2);
        let u2 = mont_mul(other.x, z1z1);
        let s1 = mont_mul(self.y, mont_mul(other.z, z2z2));
        let s2 = mont_mul(other.y, mont_mul(self.z, z1z1));
        if u1 == u2 {
            return if s1 == s2 {
                self.double()
            } else {
                Self::INFINITY
            };
        }
        let h = fe_sub(u2, u1);
        let r = fe_sub(s2, s1);
        let hh = fe_square(h);
        let hhh = mont_mul(h, hh);
        let v = mont_mul(u1, hh);
        let x3 = fe_sub(fe_sub(fe_square(r), hhh), fe_add(v, v));
        let y3 = fe_sub(mont_mul(r, fe_sub(v, x3)), mont_mul(s1, hhh));
        let z3 = mont_mul(h, mont_mul(self.z, other.z));
        Self {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    fn to_uncompressed(self) -> Result<[u8; 65], WebPushError> {
        if self.is_infinity() {
            return Err(WebPushError::CryptoFailed(
                "derived P-256 point is at infinity".to_owned(),
            ));
        }
        let z_inv = fe_inv(self.z);
        let z_inv2 = fe_square(z_inv);
        let z_inv3 = mont_mul(z_inv2, z_inv);
        let x = from_mont(mont_mul(self.x, z_inv2));
        let y = from_mont(mont_mul(self.y, z_inv3));
        let mut out = [0u8; 65];
        out[0] = 0x04;
        out[1..33].copy_from_slice(&to_be_bytes(x));
        out[33..65].copy_from_slice(&to_be_bytes(y));
        Ok(out)
    }
}

/// 由 32 字节大端 P-256 原始私钥推导 65 字节未压缩公钥（`0x04 || X || Y`）。
pub(super) fn derive_public_key(private_key: &[u8; 32]) -> Result<[u8; 65], WebPushError> {
    let generator = JacobianPoint {
        x: to_mont(GX_RAW),
        y: to_mont(GY_RAW),
        z: R,
    };
    scalar_mul_point(private_key, generator)
}

#[cfg(test)]
pub(super) fn scalar_mul_uncompressed(
    scalar: &[u8; 32],
    point: &[u8; 65],
) -> Result<[u8; 65], WebPushError> {
    if point[0] != 0x04 {
        return Err(WebPushError::InvalidSubscription(
            "P-256 public key must be uncompressed".to_owned(),
        ));
    }
    let x_raw = from_be_bytes(point[1..33].try_into().unwrap());
    let y_raw = from_be_bytes(point[33..65].try_into().unwrap());
    if ge(x_raw, P) || ge(y_raw, P) {
        return Err(WebPushError::InvalidSubscription(
            "P-256 public key coordinate out of range".to_owned(),
        ));
    }
    let (x, y, b) = (to_mont(x_raw), to_mont(y_raw), to_mont(B_RAW));
    let three = fe_add(fe_add(R, R), R);
    let rhs = fe_add(fe_sub(mont_mul(fe_square(x), x), mont_mul(three, x)), b);
    if fe_square(y) != rhs {
        return Err(WebPushError::InvalidSubscription(
            "P-256 public key is not on curve".to_owned(),
        ));
    }
    scalar_mul_point(scalar, JacobianPoint { x, y, z: R })
}

fn scalar_mul_point(scalar: &[u8; 32], base: JacobianPoint) -> Result<[u8; 65], WebPushError> {
    let scalar_fe = from_be_bytes(scalar);
    if scalar_fe == [0; 4] || ge(scalar_fe, N) {
        return Err(WebPushError::InvalidConfig(
            "VAPID private key scalar must be in 1..n".to_owned(),
        ));
    }
    let mut acc = JacobianPoint::INFINITY;
    for byte in scalar {
        for bit in (0..8).rev() {
            acc = acc.double();
            if (byte >> bit) & 1 == 1 {
                acc = acc.add(&base);
            }
        }
    }
    acc.to_uncompressed()
}
