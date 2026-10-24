//! `#[dispatch]` 按返回类型在展开处选路（autoref 特化）：满足约束时 [`ReplyWire`] 原样传值；不满足时宏展开的守卫已报错，
//! [`ReplyRejected`] 把应答换成能编码的占位类型，函数体里的 serde 约束不再对同一原因连报。
//! 约束与宏展开里的守卫一致：守卫报错时选路恰好落到不触及 serde 约束的一侧。

use super::DispatchProbe;
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::marker::PhantomData;

/// `#[dispatch]` 返回类型 `R` 的选路探针。
pub struct ReplyProbe<R>(PhantomData<fn() -> R>);

impl<R> ReplyProbe<R> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

#[derive(Clone, Copy)]
pub struct ReplyWire;

#[derive(Clone, Copy)]
pub struct ReplyRejected;

pub trait ReplyChecked {
    fn path(&self) -> ReplyWire {
        ReplyWire
    }
}

impl<T, E> ReplyChecked for ReplyProbe<Result<T, E>>
where
    T: Serialize + DeserializeOwned,
    E: Serialize + DeserializeOwned,
{
}

pub trait ReplyUnchecked {
    fn path(&self) -> ReplyRejected {
        ReplyRejected
    }
}

impl<R> ReplyUnchecked for &ReplyProbe<R> {}

impl ReplyWire {
    pub fn launder<R>(self, reply: R) -> R {
        reply
    }

    pub fn restore<R>(self, reply: R) -> R {
        reply
    }

    pub const fn probe<A, T>(self) -> DispatchProbe<A, T> {
        DispatchProbe::new()
    }
}

impl ReplyRejected {
    pub fn launder<R>(self, _: R) -> Result<(), AppErr> {
        unreachable!()
    }

    pub fn restore<R>(self, _: Result<(), AppErr>) -> R {
        unreachable!()
    }

    /// 与 [`ReplyWire::probe`] 同形，宏展开对两条路径写同一个 `probe::<A, T>()`。
    #[allow(clippy::extra_unused_type_parameters)]
    pub const fn probe<A, T>(self) -> DispatchProbe<A, ()> {
        DispatchProbe::new()
    }
}
