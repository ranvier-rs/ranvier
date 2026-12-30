//! Reads what is in a path, a query or a form: names with texts, which become what the
//! type asks for.

use crate::File;
use serde::de::value::{SeqDeserializer, StrDeserializer};
use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserializer, forward_to_deserialize_any};
use std::borrow::Cow;
use std::fmt;

type Text<'a> = (Cow<'a, str>, Cow<'a, str>);
type Pair<'a> = (Cow<'a, str>, Value<'a>);

/// What has a name.
pub(crate) enum Value<'a> {
    Param(Cow<'a, str>),
    /// Of a form, where an object is written as JSON.
    Field(String),
    File(File),
}

#[derive(Debug, PartialEq)]
pub(crate) struct ParamError(String);

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParamError {}

impl de::Error for ParamError {
    fn custom<T: fmt::Display>(text: T) -> Self {
        Self(text.to_string())
    }
}

impl ParamError {
    fn of(self, name: &str) -> Self {
        Self(format!("{name}: {self}"))
    }
}

pub(crate) fn read_path<T: de::DeserializeOwned>(pairs: Vec<Text<'_>>) -> Result<T, ParamError> {
    read_params(pairs.into_iter())
}

/// The type is an object, as for a query.
pub(crate) fn read_form<T: de::DeserializeOwned>(pairs: Vec<Pair<'_>>) -> Result<T, ParamError> {
    T::deserialize(Params(pairs))
}

fn read_params<'a, T: de::DeserializeOwned>(
    pairs: impl Iterator<Item = Text<'a>>,
) -> Result<T, ParamError> {
    read_form(
        pairs
            .map(|(name, text)| (name, Value::Param(text)))
            .collect(),
    )
}

/// The type is an object: [`Routes::contracts`](crate::Routes::contracts) sees to it.
pub(crate) fn read_query<T: de::DeserializeOwned>(query: &str) -> Result<T, ParamError> {
    read_params(form_urlencoded::parse(query.as_bytes()))
}

struct Params<'a>(Vec<Pair<'a>>);

/// Every name once, with all its values.
struct ByName<'a> {
    /// In the order of the names, and of the values with the same name.
    pairs: Vec<Pair<'a>>,
    from: usize,
    to: usize,
}

impl<'de> MapAccess<'de> for ByName<'_> {
    type Error = ParamError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, ParamError> {
        self.from = self.to;
        let Some((name, _)) = self.pairs.get(self.from) else {
            return Ok(None);
        };
        let same = self.pairs[self.from..]
            .iter()
            .take_while(|it| it.0 == *name);
        self.to = self.from + same.count();
        seed.deserialize(StrDeserializer::new(name)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, ParamError> {
        let pairs = &self.pairs[self.from..self.to];
        seed.deserialize(Values(pairs))
            .map_err(|error| error.of(&pairs[0].0))
    }
}

impl<'de> Params<'_> {
    fn one<T>(
        self,
        read: impl FnOnce(Values<'_, '_>) -> Result<T, ParamError>,
    ) -> Result<T, ParamError> {
        if self.0.len() != 1 {
            return Err(de::Error::custom("the values have names"));
        }
        read(Values(&self.0)).map_err(|error| error.of(&self.0[0].0))
    }

    fn in_order<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        visitor.visit_seq(InOrder(self.0.iter()))
    }
}

/// What is in a path, without the names, but an error says them.
struct InOrder<'b, 'a>(std::slice::Iter<'b, Pair<'a>>);

impl<'de> SeqAccess<'de> for InOrder<'_, '_> {
    type Error = ParamError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ParamError> {
        let Some(pair) = self.0.next() else {
            return Ok(None);
        };
        let value = seed.deserialize(Values(std::slice::from_ref(pair)));
        value.map(Some).map_err(|error| error.of(&pair.0))
    }
}

macro_rules! only_one {
    ($($method:ident)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
            self.one(|value| value.$method(visitor))
        }
    )*};
}

impl<'de> Deserializer<'de> for Params<'_> {
    type Error = ParamError;

    fn deserialize_map<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, ParamError> {
        // It takes no longer if somebody sends the same name a thousand times.
        self.0.sort_by(|one, other| one.0.cmp(&other.0));
        visitor.visit_map(ByName {
            pairs: self.0,
            from: 0,
            to: 0,
        })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        self.deserialize_map(visitor)
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        self.deserialize_map(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        visitor.visit_unit()
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        visitor.visit_unit()
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        visitor.visit_unit()
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        self.in_order(visitor)
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _: usize,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        self.in_order(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: usize,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        self.in_order(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        self.one(|value| value.deserialize_enum(name, variants, visitor))
    }

    only_one! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_i128 deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64
        deserialize_u128 deserialize_f32 deserialize_f64 deserialize_char deserialize_str
        deserialize_string deserialize_bytes deserialize_byte_buf deserialize_option
        deserialize_identifier
    }
}

type Json<'a> = serde_json::Deserializer<serde_json::de::IoRead<&'a [u8]>>;

/// All values with the same name. There is at least one.
#[derive(Clone, Copy)]
struct Values<'b, 'a>(&'b [Pair<'a>]);

impl<'b> Values<'b, '_> {
    fn one(self) -> Result<&'b Value<'b>, ParamError> {
        match self.0 {
            [(_, value)] => Ok(value),
            _ => Err(de::Error::custom("it is there more than once")),
        }
    }

    fn text(self) -> Result<&'b str, ParamError> {
        match self.one()? {
            Value::Param(text) => Ok(text),
            Value::Field(text) => Ok(text),
            Value::File(_) => Err(de::Error::custom("it is a file, or not UTF-8")),
        }
    }

    /// An object in a form. Nobody can borrow from it: the text does not live as long.
    fn json<T>(
        text: &str,
        read: impl FnOnce(&mut Json<'_>) -> serde_json::Result<T>,
    ) -> Result<T, ParamError> {
        let mut json = serde_json::Deserializer::from_reader(text.as_bytes());
        let value = read(&mut json).map_err(de::Error::custom)?;
        json.end().map_err(de::Error::custom)?;
        Ok(value)
    }
}

impl<'de> IntoDeserializer<'de, ParamError> for Values<'_, '_> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

macro_rules! parsed {
    ($($method:ident $visit:ident $what:literal)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
            let value = self.text()?.parse();
            visitor.$visit(value.map_err(|_| de::Error::custom($what))?)
        }
    )*};
}

const NUMBER: &str = "it is not a number";

impl<'de> Deserializer<'de> for Values<'_, '_> {
    type Error = ParamError;

    parsed! {
        deserialize_bool visit_bool "it is not true or false"
        deserialize_i8 visit_i8 "it is not a whole number, or it is too large"
        deserialize_i16 visit_i16 "it is not a whole number, or it is too large"
        deserialize_i32 visit_i32 "it is not a whole number, or it is too large"
        deserialize_i64 visit_i64 "it is not a whole number, or it is too large"
        deserialize_i128 visit_i128 "it is not a whole number, or it is too large"
        deserialize_u8 visit_u8 "it is not a whole number from 0 on, or it is too large"
        deserialize_u16 visit_u16 "it is not a whole number from 0 on, or it is too large"
        deserialize_u32 visit_u32 "it is not a whole number from 0 on, or it is too large"
        deserialize_u64 visit_u64 "it is not a whole number from 0 on, or it is too large"
        deserialize_u128 visit_u128 "it is not a whole number from 0 on, or it is too large"
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        let value = self
            .text()?
            .parse()
            .ok()
            .filter(|value: &f64| value.is_finite());
        visitor.visit_f64(value.ok_or_else(|| de::Error::custom(NUMBER))?)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        let value = self
            .text()?
            .parse()
            .ok()
            .filter(|value: &f32| value.is_finite());
        visitor.visit_f32(value.ok_or_else(|| de::Error::custom(NUMBER))?)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        visitor.visit_unit()
    }

    /// Only a text can be read as anything: whoever asks does not say as what.
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        visitor.visit_str(self.text()?)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        match self.0 {
            // A form sends a field that nobody has filled in like this.
            [(_, Value::Param(text))] if text.is_empty() => visitor.visit_none(),
            [(_, Value::Field(text))] if text.is_empty() => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        let values = self.0.iter().map(std::slice::from_ref).map(Values);
        visitor.visit_seq(SeqDeserializer::new(values))
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _: usize,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        if name != File::TYPE {
            return visitor.visit_newtype_struct(self);
        }
        match self.one()? {
            Value::File(file) => file.clone().give(visitor),
            Value::Field(text) => File::new(text.clone()).give(visitor),
            Value::Param(_) => self.deserialize_any(visitor),
        }
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParamError> {
        match self.0 {
            [(_, Value::Field(text))] => Self::json(text, |json| json.deserialize_map(visitor)),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        match self.0 {
            [(_, Value::Field(text))] => {
                Self::json(text, |json| json.deserialize_struct(name, fields, visitor))
            }
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParamError> {
        StrDeserializer::new(self.text()?).deserialize_enum(name, variants, visitor)
    }

    forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct tuple_struct identifier
    }
}
