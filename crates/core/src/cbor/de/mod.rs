mod access;
mod deserializer;

use access::Counted;
use ciborium_ll::{Decoder, Header};
use serde::de::{self, DeserializeOwned, Visitor};
use std::fmt;

/// 本实现不处理的形状（tag、不定长、保留编码）与一切解码错误都收成它，由调用方交给 ciborium 下结论。
#[derive(Debug)]
pub(super) struct Bail;

impl fmt::Display for Bail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("handled by the reference decoder")
    }
}

impl std::error::Error for Bail {}

impl de::Error for Bail {
    fn custom<M: fmt::Display>(_: M) -> Self {
        Self
    }
}

/// ciborium 的 scratch 缓冲长度：`str`、标识符与 `any` 里的短字符串以它为界，规则要与它一致。
const SCRATCH: usize = 4096;
const RECURSION_LIMIT: usize = 256;
const FALSE: u8 = 20;
const TRUE: u8 = 21;
const NULL: u8 = 22;
const UNDEFINED: u8 = 23;

#[derive(Clone, Copy)]
pub(super) enum Head {
    Unsigned(u64),
    Negative(u64),
    Bytes(usize),
    Text(usize),
    Array(usize),
    Map(usize),
    Float(f64),
    Simple(u8),
}

impl Head {
    /// 主类型 0 至 5 且参数内联在首字节里。
    #[inline(always)]
    fn inline(major: u8, value: u8) -> Self {
        match major {
            0 => Self::Unsigned(u64::from(value)),
            1 => Self::Negative(u64::from(value)),
            2 => Self::Bytes(usize::from(value)),
            3 => Self::Text(usize::from(value)),
            4 => Self::Array(usize::from(value)),
            _ => Self::Map(usize::from(value)),
        }
    }
}

pub(super) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    unread: Option<Head>,
    depth: usize,
}

/// 与 ciborium 一样只检查是否消费完输入字节：仅窥视而未取走的头部不推进已消费位置。
pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let mut reader = Reader {
        data: bytes,
        pos: 0,
        unread: None,
        depth: RECURSION_LIMIT,
    };
    let value = T::deserialize(&mut reader).ok()?;
    (reader.pos == bytes.len()).then_some(value)
}

impl<'a> Reader<'a> {
    pub(super) fn remaining_bytes(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn fixed<const N: usize>(&self, offset: usize) -> Result<[u8; N], Bail> {
        let start = self.pos + offset;
        let bytes = self.data.get(start..start + N).ok_or(Bail)?;
        Ok(bytes.try_into().unwrap_or([0; N]))
    }

    /// 内联的快路径只认参数不超过 23 的前六种头（小整数、短字符串、小容器），其余走 `pull_general`。
    #[inline(always)]
    pub(super) fn pull(&mut self) -> Result<Head, Bail> {
        if let Some(&lead) = self.data.get(self.pos)
            && lead < 0xc0
            && lead & 0x1f < 24
            && self.unread.is_none()
        {
            self.pos += 1;
            return Ok(Head::inline(lead >> 5, lead & 0x1f));
        }
        self.pull_general()
    }

    fn pull_general(&mut self) -> Result<Head, Bail> {
        if let Some(head) = self.unread.take() {
            return Ok(head);
        }
        let lead = *self.data.get(self.pos).ok_or(Bail)?;
        let (major, minor) = (lead >> 5, lead & 0x1f);
        if major == 7 {
            return self.other(lead, minor);
        }
        let (argument, used) = match minor {
            0..=23 => (u64::from(minor), 1),
            24 => (u64::from(self.fixed::<1>(1)?[0]), 2),
            25 => (u64::from(u16::from_be_bytes(self.fixed(1)?)), 3),
            26 => (u64::from(u32::from_be_bytes(self.fixed(1)?)), 5),
            27 => (u64::from_be_bytes(self.fixed(1)?), 9),
            _ => return Err(Bail),
        };
        let length = || usize::try_from(argument).map_err(|_| Bail);
        let head = match major {
            0 => Head::Unsigned(argument),
            1 => Head::Negative(argument),
            2 => Head::Bytes(length()?),
            3 => Head::Text(length()?),
            4 => Head::Array(length()?),
            5 => Head::Map(length()?),
            _ => return Err(Bail),
        };
        self.pos += used;
        Ok(head)
    }

    /// 浮点与 simple value；半精度的换算交给 ciborium-ll，免得多一份 `half` 依赖。
    fn other(&mut self, lead: u8, minor: u8) -> Result<Head, Bail> {
        let (value, used) = match minor {
            0..=23 => return self.simple(minor),
            25 => {
                let [high, low] = self.fixed(1)?;
                match Decoder::from(&[lead, high, low][..]).pull() {
                    Ok(Header::Float(value)) => (value, 3),
                    _ => return Err(Bail),
                }
            }
            26 => (f64::from(f32::from_be_bytes(self.fixed(1)?)), 5),
            27 => (f64::from_be_bytes(self.fixed(1)?), 9),
            _ => return Err(Bail),
        };
        self.pos += used;
        Ok(Head::Float(value))
    }

    fn simple(&mut self, value: u8) -> Result<Head, Bail> {
        self.pos += 1;
        Ok(Head::Simple(value))
    }

    pub(super) fn take(&mut self, length: usize) -> Result<&'a [u8], Bail> {
        let end = self.pos.checked_add(length).ok_or(Bail)?;
        let bytes = self.data.get(self.pos..end).ok_or(Bail)?;
        self.pos = end;
        Ok(bytes)
    }

    fn text(&mut self, length: usize) -> Result<&'a str, Bail> {
        std::str::from_utf8(self.take(length)?).map_err(|_| Bail)
    }

    pub(super) fn nested<R>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<R, Bail>,
    ) -> Result<R, Bail> {
        if self.depth == 0 {
            return Err(Bail);
        }
        self.depth -= 1;
        let result = body(self);
        self.depth += 1;
        result
    }

    pub(super) fn enter_enum(&mut self, name: &str) -> Result<(), Bail> {
        if name == "@@TAG@@" {
            return Err(Bail);
        }
        match self.pull()? {
            Head::Map(1) => Ok(()),
            head @ Head::Text(_) => {
                self.unread = Some(head);
                Ok(())
            }
            _ => Err(Bail),
        }
    }

    fn signed(&mut self) -> Result<i64, Bail> {
        match self.pull()? {
            Head::Unsigned(x) if i64::try_from(x).is_ok() => Ok(x as i64),
            Head::Negative(x) if i64::try_from(x).is_ok() => Ok(x as i64 ^ !0),
            _ => Err(Bail),
        }
    }

    /// 序号、金额这类整数大多落在 1 与 2 字节形式，先不经 `Head` 直接读出。
    #[inline(always)]
    fn unsigned(&mut self) -> Result<u64, Bail> {
        if self.unread.is_none() {
            let rest = self.data.get(self.pos..).unwrap_or_default();
            match *rest {
                [lead @ 0..=0x17, ..] => {
                    self.pos += 1;
                    return Ok(u64::from(lead));
                }
                [0x18, byte, ..] => {
                    self.pos += 2;
                    return Ok(u64::from(byte));
                }
                [0x19, high, low, ..] => {
                    self.pos += 3;
                    return Ok(u64::from(u16::from_be_bytes([high, low])));
                }
                _ => {}
            }
        }
        match self.pull()? {
            Head::Unsigned(x) => Ok(x),
            _ => Err(Bail),
        }
    }

    fn float(&mut self) -> Result<f64, Bail> {
        match self.pull()? {
            Head::Float(x) => Ok(x),
            _ => Err(Bail),
        }
    }

    fn sequence<'de, V: Visitor<'de>>(
        &mut self,
        mut length: usize,
        visitor: V,
    ) -> Result<V::Value, Bail> {
        let value = self.nested(|me| visitor.visit_seq(Counted::new(me, &mut length)))?;
        (length == 0).then_some(value).ok_or(Bail)
    }

    fn mapping<'de, V: Visitor<'de>>(
        &mut self,
        mut length: usize,
        visitor: V,
    ) -> Result<V::Value, Bail> {
        let value = self.nested(|me| visitor.visit_map(Counted::new(me, &mut length)))?;
        (length == 0).then_some(value).ok_or(Bail)
    }
}
