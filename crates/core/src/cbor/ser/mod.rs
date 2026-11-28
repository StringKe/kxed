mod compound;
mod serializer;

use ciborium_ll::{Encoder, Header};
use serde::ser::{self, Serialize};
use std::fmt;

/// 编码的三种失败：超限、类型自己报错、遇到本实现不写的 tag 形状（调用方回落到 ciborium）。
#[derive(Debug)]
pub(super) enum Failure {
    TooLarge,
    Unsupported,
    Invalid(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => formatter.write_str("encoded value exceeds its wire limit"),
            Self::Unsupported => formatter.write_str("shape handled by the reference encoder"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for Failure {}

impl ser::Error for Failure {
    fn custom<M: fmt::Display>(message: M) -> Self {
        Self::Invalid(message.to_string())
    }
}

type Done = Result<(), Failure>;

const NULL: u8 = 0xf6;
const BREAK: u8 = 0xff;
const MAJOR_UNSIGNED: u8 = 0;
const MAJOR_NEGATIVE: u8 = 1;
const MAJOR_BYTES: u8 = 2;
const MAJOR_TEXT: u8 = 3;
const MAJOR_ARRAY: u8 = 4;
const MAJOR_MAP: u8 = 5;
const MAJOR_TAG: u8 = 6;
const TAG_BIGPOS: u64 = 2;
const TAG_BIGNEG: u64 = 3;
const TAG_NAME: &str = "@@TAG@@";

/// 写进 `Vec` 并在每次写入前核对上限：超限就失败，不先编出完整值再比长度。
pub(super) struct Serializer<'a> {
    out: &'a mut Vec<u8>,
    limit: usize,
}

pub(super) fn encode<T: Serialize + ?Sized>(value: &T, out: &mut Vec<u8>, limit: usize) -> Done {
    value.serialize(&mut Serializer { out, limit })
}

impl<'b> Serializer<'b> {
    #[inline]
    fn put(&mut self, bytes: &[u8]) -> Done {
        if bytes.len() > self.limit.saturating_sub(self.out.len()) {
            return Err(Failure::TooLarge);
        }
        self.out.extend_from_slice(bytes);
        Ok(())
    }

    /// 与 ciborium 同一规则：值不超过 23 内联，其后按 1、2、4、8 字节最短形式写。
    #[inline]
    fn head(&mut self, major: u8, value: u64) -> Done {
        let lead = major << 5;
        if value < 24 {
            self.put(&[lead | value as u8])
        } else if value <= u64::from(u8::MAX) {
            self.put(&[lead | 24, value as u8])
        } else if value <= u64::from(u16::MAX) {
            let [high, low] = (value as u16).to_be_bytes();
            self.put(&[lead | 25, high, low])
        } else if value <= u64::from(u32::MAX) {
            let [a, b, c, d] = (value as u32).to_be_bytes();
            self.put(&[lead | 26, a, b, c, d])
        } else {
            let [a, b, c, d, e, f, g, h] = value.to_be_bytes();
            self.put(&[lead | 27, a, b, c, d, e, f, g, h])
        }
    }

    #[inline]
    fn text(&mut self, value: &str) -> Done {
        self.head(MAJOR_TEXT, value.len() as u64)?;
        self.put(value.as_bytes())
    }

    /// 超出 64 位的整数写成 tag 2 或 3 加定长字节串，去掉前导零。
    fn bignum(&mut self, tag: u64, raw: u128) -> Done {
        let bytes = raw.to_be_bytes();
        let start = bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(bytes.len());
        self.head(MAJOR_TAG, tag)?;
        self.head(MAJOR_BYTES, (bytes.len() - start) as u64)?;
        self.put(&bytes[start..])
    }

    /// 浮点的最短宽度由 ciborium-ll 决定，输出因此与它一致。
    fn float(&mut self, value: f64) -> Done {
        let start = self.out.len();
        let pushed = Encoder::from(&mut *self.out).push(Header::Float(value));
        if pushed.is_err() || self.out.len() > self.limit {
            self.out.truncate(start);
            return Err(Failure::TooLarge);
        }
        Ok(())
    }

    fn open<'a>(
        &'a mut self,
        major: u8,
        length: Option<usize>,
    ) -> Result<Compound<'a, 'b>, Failure> {
        match length {
            Some(length) => self.head(major, length as u64)?,
            None => self.put(&[(major << 5) | 31])?,
        }
        Ok(Compound {
            ser: self,
            ending: length.is_none(),
        })
    }

    fn variant(&mut self, variant: &str) -> Done {
        self.head(MAJOR_MAP, 1)?;
        self.text(variant)
    }
}

pub(super) struct Compound<'a, 'b> {
    ser: &'a mut Serializer<'b>,
    ending: bool,
}

impl Compound<'_, '_> {
    fn finish(self) -> Done {
        if self.ending {
            self.ser.put(&[BREAK])?;
        }
        Ok(())
    }
}
