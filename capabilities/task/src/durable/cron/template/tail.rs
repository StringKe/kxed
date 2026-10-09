use crate::{CronMisfire, CronOverlap};
use serde::ser::SerializeTuple;

/// 模板的尾字段按顺序是名字、App 标记、`App::cron` 代次、misfire 与 overlap。
/// 只写到最后一个非缺省字段为止，缺省的计划与早期版本写下的字节相同，内容派生的 id 也不变；
/// 读取时缺几个字段就补几个零字节，零字节恰好是每个字段的缺省值。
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
