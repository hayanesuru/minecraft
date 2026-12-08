use crate::{ByteArray, CompoundTag, IntArray, ListInfo, ListTag, LongArray, StringTag, TagType};
use alloc::vec::Vec;
use haya_collection::capacity_fix;
use mser::{Error, Read, Reader, Write, Writer};

#[derive(Clone)]
#[allow(dead_code)]
pub(crate) enum ListPrimitive {
    Byte(Vec<i8>),
    Short(Vec<i16>),
    Int(Vec<i32>),
    Long(Vec<i64>),
    Float(Vec<f32>),
    Double(Vec<f64>),
}

impl From<ListPrimitive> for ListTag {
    fn from(value: ListPrimitive) -> Self {
        match value {
            ListPrimitive::Byte(x) => Self::Byte(x),
            ListPrimitive::Short(x) => Self::Short(x),
            ListPrimitive::Int(x) => Self::Int(x),
            ListPrimitive::Long(x) => Self::Long(x),
            ListPrimitive::Float(x) => Self::Float(x),
            ListPrimitive::Double(x) => Self::Double(x),
        }
    }
}

impl<'a> Read<'a> for ListInfo {
    fn read(buf: &mut Reader) -> Result<Self, Error> {
        let t = TagType::read(buf)?;
        let l = u32::read(buf)?;
        Ok(Self(t, l))
    }
}

impl Write for ListInfo {
    unsafe fn write(&self, w: &mut Writer) {
        unsafe {
            self.0.write(w);
            self.1.write(w);
        }
    }

    fn len_s(&self) -> usize {
        self.0.len_s() + self.1.len_s()
    }
}

impl From<Vec<u8>> for ListTag {
    #[inline]
    fn from(value: Vec<u8>) -> Self {
        let mut me = core::mem::ManuallyDrop::new(value);
        Self::Byte(unsafe {
            Vec::from_raw_parts(me.as_mut_ptr().cast::<i8>(), me.len(), me.capacity())
        })
    }
}

impl From<Vec<i8>> for ListTag {
    #[inline]
    fn from(value: Vec<i8>) -> Self {
        Self::Byte(value)
    }
}

impl From<Vec<i16>> for ListTag {
    #[inline]
    fn from(value: Vec<i16>) -> Self {
        Self::Short(value)
    }
}

impl From<Vec<i32>> for ListTag {
    #[inline]
    fn from(value: Vec<i32>) -> Self {
        Self::Int(value)
    }
}

impl From<Vec<i64>> for ListTag {
    #[inline]
    fn from(value: Vec<i64>) -> Self {
        Self::Long(value)
    }
}

impl From<Vec<f32>> for ListTag {
    #[inline]
    fn from(value: Vec<f32>) -> Self {
        Self::Float(value)
    }
}

impl From<Vec<f64>> for ListTag {
    #[inline]
    fn from(value: Vec<f64>) -> Self {
        Self::Double(value)
    }
}

impl From<Vec<StringTag>> for ListTag {
    #[inline]
    fn from(value: Vec<StringTag>) -> Self {
        Self::String(value)
    }
}

impl From<Vec<Vec<i8>>> for ListTag {
    #[inline]
    fn from(value: Vec<Vec<i8>>) -> Self {
        Self::ByteArray(value)
    }
}

impl From<Vec<Vec<i32>>> for ListTag {
    #[inline]
    fn from(value: Vec<Vec<i32>>) -> Self {
        Self::IntArray(value)
    }
}

impl From<Vec<Vec<i64>>> for ListTag {
    #[inline]
    fn from(value: Vec<Vec<i64>>) -> Self {
        Self::LongArray(value)
    }
}

impl From<Vec<Self>> for ListTag {
    #[inline]
    fn from(value: Vec<Self>) -> Self {
        Self::List(value)
    }
}

impl From<Vec<CompoundTag>> for ListTag {
    #[inline]
    fn from(value: Vec<CompoundTag>) -> Self {
        Self::Compound(value)
    }
}

impl ListTag {
    pub fn list_info(&self) -> ListInfo {
        match self {
            Self::None => ListInfo(TagType::End, 0),
            Self::Byte(items) => ListInfo(TagType::Byte, items.len() as _),
            Self::Short(items) => ListInfo(TagType::Short, items.len() as _),
            Self::Int(items) => ListInfo(TagType::Int, items.len() as _),
            Self::Long(items) => ListInfo(TagType::Long, items.len() as _),
            Self::Float(items) => ListInfo(TagType::Float, items.len() as _),
            Self::Double(items) => ListInfo(TagType::Double, items.len() as _),
            Self::String(items) => ListInfo(TagType::String, items.len() as _),
            Self::ByteArray(items) => ListInfo(TagType::ByteArray, items.len() as _),
            Self::IntArray(items) => ListInfo(TagType::IntArray, items.len() as _),
            Self::LongArray(items) => ListInfo(TagType::LongArray, items.len() as _),
            Self::List(items) => ListInfo(TagType::List, items.len() as _),
            Self::Compound(items) => ListInfo(TagType::Compound, items.len() as _),
        }
    }

    pub fn shrink_to_fit(&mut self) {
        match self {
            Self::None => (),
            Self::Byte(items) => items.shrink_to_fit(),
            Self::Short(items) => items.shrink_to_fit(),
            Self::Int(items) => items.shrink_to_fit(),
            Self::Long(items) => items.shrink_to_fit(),
            Self::Float(items) => items.shrink_to_fit(),
            Self::Double(items) => items.shrink_to_fit(),
            Self::String(items) => items.shrink_to_fit(),
            Self::ByteArray(items) => items.shrink_to_fit(),
            Self::IntArray(items) => items.shrink_to_fit(),
            Self::LongArray(items) => items.shrink_to_fit(),
            Self::List(items) => items.shrink_to_fit(),
            Self::Compound(items) => items.shrink_to_fit(),
        }
    }
}

impl ListInfo {
    pub(crate) fn list_no_rec(self, n: &mut Reader) -> Result<ListTag, Error> {
        let len = self.1 as usize;
        match self.0 {
            TagType::End => Ok(ListTag::None),
            TagType::Byte => Ok(ListTag::Byte(Vec::from(crate::byte_array::u8_to_i8_slice(
                n.read_slice(len)?,
            )))),
            TagType::Short => unsafe {
                Ok(ListTag::Short(short_list(
                    len,
                    n.read_slice(len.checked_mul(2).ok_or(Error)?)?,
                )))
            },
            TagType::Int => unsafe {
                Ok(ListTag::Int(int_list(
                    len,
                    n.read_slice(len.checked_mul(4).ok_or(Error)?)?,
                )))
            },
            TagType::Long => unsafe {
                Ok(ListTag::Long(long_list(
                    len,
                    n.read_slice(len.checked_mul(8).ok_or(Error)?)?,
                )))
            },
            TagType::Float => unsafe {
                Ok(ListTag::Float(f32_list(
                    len,
                    n.read_slice(len.checked_mul(4).ok_or(Error)?)?,
                )))
            },
            TagType::Double => unsafe {
                Ok(ListTag::Double(f64_list(
                    len,
                    n.read_slice(len.checked_mul(8).ok_or(Error)?)?,
                )))
            },
            TagType::ByteArray => {
                n.ensure(len.checked_mul(4).ok_or(Error)?)?;
                let mut list = capacity_fix(len);
                for _ in 0..len {
                    list.push(ByteArray::read(n)?.0);
                }
                Ok(ListTag::ByteArray(list))
            }
            TagType::String => {
                n.ensure(len.checked_mul(2).ok_or(Error)?)?;
                let mut list = capacity_fix(len);
                for _ in 0..len {
                    list.push(StringTag::read(n)?);
                }
                Ok(ListTag::String(list))
            }
            TagType::List => Ok(ListTag::List(capacity_fix(len))),
            TagType::Compound => Ok(ListTag::Compound(capacity_fix(len))),
            TagType::IntArray => {
                n.ensure(len.checked_mul(4).ok_or(Error)?)?;
                let mut list = capacity_fix(len);
                for _ in 0..len {
                    list.push(IntArray::read(n)?.0);
                }
                Ok(ListTag::IntArray(list))
            }
            TagType::LongArray => {
                n.ensure(len.checked_mul(4).ok_or(Error)?)?;
                let mut list = capacity_fix(len);
                for _ in 0..len {
                    list.push(LongArray::read(n)?.0);
                }
                Ok(ListTag::LongArray(list))
            }
        }
    }
}

pub(crate) unsafe fn long_list(len: usize, slice: &[u8]) -> Vec<i64> {
    debug_assert_eq!(len * 8, slice.len());

    let mut v = Vec::<i64>::with_capacity(len);
    let s = v.as_mut_ptr();
    for index in 0..len {
        unsafe {
            *s.add(index) = i64::from_be_bytes(*slice.as_ptr().add(index * 8).cast::<[u8; 8]>());
        }
    }
    unsafe { v.set_len(len) }
    v
}

pub(crate) unsafe fn int_list(len: usize, slice: &[u8]) -> Vec<i32> {
    debug_assert_eq!(len * 4, slice.len());

    let mut v = Vec::<i32>::with_capacity(len);
    let s = v.as_mut_ptr();
    for index in 0..len {
        unsafe {
            *s.add(index) = i32::from_be_bytes(*slice.as_ptr().add(index * 4).cast::<[u8; 4]>());
        }
    }
    unsafe { v.set_len(len) }
    v
}

pub(crate) unsafe fn short_list(len: usize, slice: &[u8]) -> Vec<i16> {
    debug_assert_eq!(len * 2, slice.len());

    let mut v = Vec::<i16>::with_capacity(len);
    let s = v.as_mut_ptr();
    for index in 0..len {
        unsafe {
            *s.add(index) = i16::from_be_bytes(*slice.as_ptr().add(index * 2).cast::<[u8; 2]>());
        }
    }
    unsafe { v.set_len(len) }
    v
}

pub(crate) unsafe fn f32_list(len: usize, slice: &[u8]) -> Vec<f32> {
    debug_assert_eq!(len * 4, slice.len());

    let mut v = Vec::<f32>::with_capacity(len);
    let s = v.as_mut_ptr();
    for index in 0..len {
        unsafe {
            *s.add(index) = f32::from_be_bytes(*slice.as_ptr().add(index * 4).cast::<[u8; 4]>());
        }
    }
    unsafe { v.set_len(len) }
    v
}

pub(crate) unsafe fn f64_list(len: usize, slice: &[u8]) -> Vec<f64> {
    debug_assert_eq!(len * 8, slice.len());

    let mut v = Vec::<f64>::with_capacity(len);
    let s = v.as_mut_ptr();
    for index in 0..len {
        unsafe {
            *s.add(index) = f64::from_be_bytes(*slice.as_ptr().add(index * 8).cast::<[u8; 8]>());
        }
    }
    unsafe { v.set_len(len) }
    v
}
