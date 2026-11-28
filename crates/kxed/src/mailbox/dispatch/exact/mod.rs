//! 本机 dispatch 的免编码快速路径。参数与返回值都是 [`WireExact`] 时不做 CBOR 往返，只按与 CBOR 逐字节一致的长度判定帧上限，结局与远端执行相同；其余类型仍走编码往返。
//! `#[dispatch]` 用 autoref 在编译期二选一：`(&DispatchProbe::<A, T>::new()).select()`。

use super::guard::run_local_until;
use super::local::{decode_recycled, envelope_len, take_buffer};
use super::wire::{encode_reply_into, DispatchReply};
use super::{local_handler_error, DispatchError, DispatchRoute};
use bytes::Bytes;
use kxed_core::audit::{current_actor, within_actor};
use kxed_runtime::fabric::AskHandlerError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::pin;

mod sealed {
    pub trait Sealed {}

    /// 编码结果不是 CBOR null 的类型。`Some(v)` 不加包装字节，`v` 编成 null 时远端会解成 `None`，这类组合不走快速路径。
    pub trait Present {}
}

/// CBOR 编码长度可不编码即精确算出的类型。sealed：长度规则必须与 ciborium 一致，只由框架实现。
/// 浮点按能否无损缩短选 2、4 或 8 字节，超出 u64 的 128 位整数按 bignum 编码，二者均走常规编码路径。
pub trait WireExact: sealed::Sealed + Send + 'static {
    fn wire_len(&self) -> usize;
}

/// 整数、长度与元素个数共用的 CBOR 头长度。
const fn head(value: u64) -> usize {
    match value {
        0..=23 => 1,
        24..=0xff => 2,
        0x100..=0xffff => 3,
        0x1_0000..=0xffff_ffff => 5,
        _ => 9,
    }
}

fn prefixed(len: usize) -> usize {
    head(len as u64) + len
}

impl sealed::Sealed for () {}
impl WireExact for () {
    fn wire_len(&self) -> usize {
        1
    }
}

impl sealed::Sealed for bool {}
impl sealed::Present for bool {}
impl WireExact for bool {
    fn wire_len(&self) -> usize {
        1
    }
}

macro_rules! unsigned {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl sealed::Present for $ty {}
        impl WireExact for $ty {
            fn wire_len(&self) -> usize {
                head(*self as u64)
            }
        }
    )*};
}

macro_rules! signed {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl sealed::Present for $ty {}
        impl WireExact for $ty {
            fn wire_len(&self) -> usize {
                let value = *self as i64;
                head(if value < 0 { !(value as u64) } else { value as u64 })
            }
        }
    )*};
}

unsigned!(u8, u16, u32, u64, usize);
signed!(i8, i16, i32, i64, isize);

impl sealed::Sealed for char {}
impl sealed::Present for char {}
impl WireExact for char {
    fn wire_len(&self) -> usize {
        prefixed(self.len_utf8())
    }
}

impl sealed::Sealed for String {}
impl sealed::Present for String {}
impl WireExact for String {
    fn wire_len(&self) -> usize {
        prefixed(self.len())
    }
}

impl sealed::Sealed for Bytes {}
impl sealed::Present for Bytes {}
impl WireExact for Bytes {
    fn wire_len(&self) -> usize {
        prefixed(self.len())
    }
}

impl<T: WireExact> sealed::Sealed for Vec<T> {}
impl<T: WireExact> sealed::Present for Vec<T> {}
impl<T: WireExact> WireExact for Vec<T> {
    fn wire_len(&self) -> usize {
        head(self.len() as u64) + self.iter().map(WireExact::wire_len).sum::<usize>()
    }
}

impl<T: WireExact + sealed::Present> sealed::Sealed for Option<T> {}
impl<T: WireExact + sealed::Present> WireExact for Option<T> {
    fn wire_len(&self) -> usize {
        self.as_ref().map_or(1, WireExact::wire_len)
    }
}

macro_rules! tuple {
    ($($name:ident),+) => {
        impl<$($name: WireExact),+> sealed::Sealed for ($($name,)+) {}
        impl<$($name: WireExact),+> sealed::Present for ($($name,)+) {}
        impl<$($name: WireExact),+> WireExact for ($($name,)+) {
            #[allow(non_snake_case)]
            fn wire_len(&self) -> usize {
                let ($($name,)+) = self;
                1 $(+ $name.wire_len())+
            }
        }
    };
}

tuple!(A);
tuple!(A, B);
tuple!(A, B, C);
tuple!(A, B, C, D);
tuple!(A, B, C, D, E);
tuple!(A, B, C, D, E, F);

/// `DispatchReply::Ok(v)` 编成单键 map：map 头 1 字节加文本 `"Ok"` 3 字节。
const REPLY_OK_OVERHEAD: usize = 4;

/// 参数类型 `A` 与成功返回类型 `T` 的选择探针。
pub struct DispatchProbe<A, T>(PhantomData<fn() -> (A, T)>);

impl<A, T> DispatchProbe<A, T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

pub struct ExactLocal;
pub struct EncodedLocal;

pub trait SelectExact {
    fn select(&self) -> ExactLocal {
        ExactLocal
    }
}

impl<A: WireExact, T: WireExact> SelectExact for DispatchProbe<A, T> {}

pub trait SelectEncoded {
    fn select(&self) -> EncodedLocal {
        EncodedLocal
    }
}

impl<A, T> SelectEncoded for &DispatchProbe<A, T> {}

impl EncodedLocal {
    pub fn run<A, T, E, F, Fut>(
        self,
        route: DispatchRoute,
        identity: &'static str,
        version: u32,
        args: A,
        deadline: tokio::time::Instant,
        call: F,
    ) -> impl Future<Output = Result<T, E>> + use<A, T, E, F, Fut>
    where
        A: Serialize + DeserializeOwned,
        T: Serialize + DeserializeOwned,
        E: Serialize + DeserializeOwned + From<DispatchError>,
        F: FnOnce(A) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        super::dispatch_local_until(route, identity, version, &args, deadline, call)
    }
}

enum Exact<T, E> {
    Ok(T),
    Err(E),
}

impl ExactLocal {
    pub fn run<A, T, E, F, Fut>(
        self,
        route: DispatchRoute,
        identity: &'static str,
        version: u32,
        args: A,
        deadline: tokio::time::Instant,
        call: F,
    ) -> impl Future<Output = Result<T, E>> + use<A, T, E, F, Fut>
    where
        A: WireExact,
        T: WireExact,
        E: Serialize + DeserializeOwned + From<DispatchError>,
        F: FnOnce(A) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let actor = current_actor();
        let fits = envelope_len(identity, version, args.wire_len(), &actor)
            <= kxed_runtime::fabric::MAX_PAYLOAD;
        async move {
            if !fits {
                return Err(E::from(DispatchError::TooLarge));
            }
            let execution = pin!(Some(within_actor(actor, async move {
                match call(args).await {
                    Ok(value)
                        if REPLY_OK_OVERHEAD + value.wire_len()
                            <= kxed_runtime::fabric::MAX_PAYLOAD =>
                    {
                        Ok(Exact::Ok(value))
                    }
                    Ok(_) => Err(AskHandlerError::TooLarge),
                    Err(error) => {
                        let reply = DispatchReply::<(), E>::BusinessErr(error);
                        encode_reply_into(identity, &reply, take_buffer()).map(Exact::Err)
                    }
                }
            })));
            let outcome = run_local_until(&route.runtime, identity, execution, deadline).await;
            drop(route);
            match outcome {
                Ok(Ok(Exact::Ok(value))) => Ok(value),
                Ok(Ok(Exact::Err(bytes))) => match decode_recycled::<DispatchReply<(), E>>(bytes) {
                    Some(DispatchReply::BusinessErr(error)) => Err(error),
                    _ => Err(E::from(DispatchError::ReplyUndecodable)),
                },
                Ok(Err(error)) => Err(E::from(local_handler_error(error))),
                Err(error) => Err(E::from(error.into_dispatch())),
            }
        }
    }
}

mod reply_path;

pub use reply_path::{ReplyChecked, ReplyProbe, ReplyRejected, ReplyUnchecked, ReplyWire};

#[cfg(test)]
mod tests;
