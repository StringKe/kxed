use super::{Compound, Done, Failure};
use serde::ser::{self, Serialize};

macro_rules! sequence_like {
    ($trait:ident, $method:ident) => {
        impl ser::$trait for Compound<'_, '_> {
            type Ok = ();
            type Error = Failure;
            #[inline]
            fn $method<U: ?Sized + Serialize>(&mut self, value: &U) -> Done {
                value.serialize(&mut *self.ser)
            }
            fn end(self) -> Done {
                self.finish()
            }
        }
    };
}

sequence_like!(SerializeSeq, serialize_element);
sequence_like!(SerializeTuple, serialize_element);
sequence_like!(SerializeTupleStruct, serialize_field);
sequence_like!(SerializeTupleVariant, serialize_field);

impl ser::SerializeMap for Compound<'_, '_> {
    type Ok = ();
    type Error = Failure;
    #[inline]
    fn serialize_key<U: ?Sized + Serialize>(&mut self, key: &U) -> Done {
        key.serialize(&mut *self.ser)
    }
    #[inline]
    fn serialize_value<U: ?Sized + Serialize>(&mut self, value: &U) -> Done {
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Done {
        self.finish()
    }
}

macro_rules! struct_like {
    ($trait:ident) => {
        impl ser::$trait for Compound<'_, '_> {
            type Ok = ();
            type Error = Failure;
            #[inline]
            fn serialize_field<U: ?Sized + Serialize>(
                &mut self,
                key: &'static str,
                value: &U,
            ) -> Done {
                self.ser.text(key)?;
                value.serialize(&mut *self.ser)
            }
            fn end(self) -> Done {
                self.finish()
            }
        }
    };
}

struct_like!(SerializeStruct);
struct_like!(SerializeStructVariant);
