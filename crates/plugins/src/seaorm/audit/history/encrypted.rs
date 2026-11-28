//! 宏在展开处按字段的真实类型判断加密列：类型别名在类型检查时已展开，`(&EncryptedProbe::<T>::new()).is_encrypted()` 对 `Encrypted<_>` 与 `Option<Encrypted<_>>` 命中 [`IsEncrypted`]，其余类型经多一层引用落到 [`NotEncrypted`]。

use crate::seaorm::Encrypted;
use std::marker::PhantomData;

pub struct EncryptedProbe<T>(PhantomData<T>);

impl<T> EncryptedProbe<T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

pub trait IsEncrypted {
    fn is_encrypted(&self) -> bool {
        true
    }
}

impl<T> IsEncrypted for EncryptedProbe<Encrypted<T>> {}
impl<T> IsEncrypted for EncryptedProbe<Option<Encrypted<T>>> {}

pub trait NotEncrypted {
    fn is_encrypted(&self) -> bool {
        false
    }
}

impl<T> NotEncrypted for &EncryptedProbe<T> {}
