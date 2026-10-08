//! 本机 dispatch 的免编码快速路径。参数与返回值都是 [`WireExact`] 时不做 postcard 往返，
//! 只按与 postcard 逐字节一致的长度判定帧上限，结局与远端执行相同；其余类型仍走 postcard。
//! `#[dispatch]` 用 autoref 在编译期二选一：`(&DispatchProbe::<A, T>::new()).select()`。

use super::dispatch::{local_handler_error, DispatchError, DispatchRoute};
use super::dispatch_guard::run_local_until;
use super::dispatch_local::{decode_recycled, envelope_len, take_buffer};
use super::dispatch_wire::{encode_reply_into, varint_len, DispatchReply};
use crate::Bytes;
use kxed_core::audit::{as_actor, current_actor};
use kxed_fabric::AskHandlerError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::pin;

mod sealed {
    pub trait Sealed {}
}

/// postcard 编码长度可以不编码就精确算出的类型。sealed：长度规则必须与 postcard 一致，只由框架实现。
pub trait WireExact: sealed::Sealed + Send + 'static {
    fn wire_len(&self) -> usize;
}

macro_rules! fixed {
    ($($ty:ty => $len:expr),* $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl WireExact for $ty {
            fn wire_len(&self) -> usize {
                $len
            }
        }
    )*};
}

fixed!(() => 0, bool => 1, u8 => 1, i8 => 1, f32 => 4, f64 => 8);

macro_rules! unsigned {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl WireExact for $ty {
            fn wire_len(&self) -> usize {
                varint_len_u128(*self as u128)
            }
        }
    )*};
}

macro_rules! signed {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl WireExact for $ty {
            fn wire_len(&self) -> usize {
                let value = *self as i128;
                varint_len_u128(((value << 1) ^ (value >> 127)) as u128)
            }
        }
    )*};
}

unsigned!(u16, u32, u64, u128, usize);
signed!(i16, i32, i64, i128, isize);

fn varint_len_u128(mut value: u128) -> usize {
    let mut len = 1;
    while value >= 0x80 {
        value >>= 7;
        len += 1;
    }
    len
}

fn prefixed(len: usize) -> usize {
    varint_len(len) + len
}

impl sealed::Sealed for char {}
impl WireExact for char {
    fn wire_len(&self) -> usize {
        prefixed(self.len_utf8())
    }
}

impl sealed::Sealed for String {}
impl WireExact for String {
    fn wire_len(&self) -> usize {
        prefixed(self.len())
    }
}

impl sealed::Sealed for Bytes {}
impl WireExact for Bytes {
    fn wire_len(&self) -> usize {
        prefixed(self.len())
    }
}

impl<T: WireExact> sealed::Sealed for Vec<T> {}
impl<T: WireExact> WireExact for Vec<T> {
    fn wire_len(&self) -> usize {
        varint_len(self.len()) + self.iter().map(WireExact::wire_len).sum::<usize>()
    }
}

impl<T: WireExact> sealed::Sealed for Option<T> {}
impl<T: WireExact> WireExact for Option<T> {
    fn wire_len(&self) -> usize {
        1 + self.as_ref().map_or(0, WireExact::wire_len)
    }
}

macro_rules! tuple {
    ($($name:ident),+) => {
        impl<$($name: WireExact),+> sealed::Sealed for ($($name,)+) {}
        impl<$($name: WireExact),+> WireExact for ($($name,)+) {
            #[allow(non_snake_case)]
            fn wire_len(&self) -> usize {
                let ($($name,)+) = self;
                0 $(+ $name.wire_len())+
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

/// 参数类型 `A` 与成功返回类型 `T` 的选择探针。
pub struct DispatchProbe<A, T>(PhantomData<fn() -> (A, T)>);

impl<A, T> DispatchProbe<A, T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

pub struct ExactLocal;
pub struct PostcardLocal;

pub trait SelectExact {
    fn select(&self) -> ExactLocal {
        ExactLocal
    }
}

impl<A: WireExact, T: WireExact> SelectExact for DispatchProbe<A, T> {}

pub trait SelectPostcard {
    fn select(&self) -> PostcardLocal {
        PostcardLocal
    }
}

impl<A, T> SelectPostcard for &DispatchProbe<A, T> {}

impl PostcardLocal {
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
        let fits =
            envelope_len(identity, version, args.wire_len(), &actor) <= kxed_fabric::MAX_PAYLOAD;
        async move {
            if !fits {
                return Err(E::from(DispatchError::TooLarge));
            }
            let execution = pin!(Some(as_actor(actor, async move {
                match call(args).await {
                    // `DispatchReply::Ok` 的变体号占 1 字节。
                    Ok(value) if value.wire_len() < kxed_fabric::MAX_PAYLOAD => {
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

#[cfg(test)]
mod tests;
