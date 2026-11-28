use crate::task::{CronMisfire, CronOverlap};
use serde::ser::SerializeTuple;

/// 模板尾部可选字段依次为名称、App 托管标记、`App::cron` 代次、misfire 与 overlap；序列化仅写入至最后一个非缺省字段以保持缺省计划字节与内容派生 ID 稳定，反序列化对省略字段补零还原默认值。
#[derive(Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Tail {
    pub name: Option<String>,
    pub managed: bool,
    pub generation: u64,
    pub misfire: u8,
    pub overlap: u8,
}

pub(super) const TAIL_FIELDS: usize = 5;

impl Tail {
    fn written(&self) -> usize {
        if self.overlap != 0 {
            5
        } else if self.misfire != 0 {
            4
        } else if self.generation != 0 {
            3
        } else if self.managed {
            2
        } else {
            usize::from(self.name.is_some())
        }
    }

    pub fn misfire(&self) -> Option<CronMisfire> {
        CronMisfire::from_wire(self.misfire)
    }

    pub fn overlap(&self) -> Option<CronOverlap> {
        CronOverlap::from_wire(self.overlap)
    }
}

impl serde::Serialize for Tail {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let written = self.written();
        let mut tuple = serializer.serialize_tuple(written)?;
        if written >= 1 {
            tuple.serialize_element(&self.name)?;
        }
        if written >= 2 {
            tuple.serialize_element(&self.managed)?;
        }
        if written >= 3 {
            tuple.serialize_element(&self.generation)?;
        }
        if written >= 4 {
            tuple.serialize_element(&self.misfire)?;
        }
        if written >= 5 {
            tuple.serialize_element(&self.overlap)?;
        }
        tuple.end()
    }
}
