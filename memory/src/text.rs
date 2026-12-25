use crate::{Error, OwnedBuffer, Quota};
use std::{
    ops::{Deref, Range},
    sync::Arc,
};

#[derive(Clone)]
pub struct ChargedText {
    backing: Arc<OwnedBuffer>,
    range: Range<usize>,
}
impl ChargedText {
    pub fn new(quota: Arc<Quota>, text: &str, maximum: usize) -> Result<Self, Error> {
        let mut backing = OwnedBuffer::new(quota, maximum)?;
        backing.try_append(text.as_bytes())?;
        Self::from_buffer(backing)
    }
    pub fn from_buffer(backing: OwnedBuffer) -> Result<Self, Error> {
        std::str::from_utf8(backing.as_slice()).map_err(|_| Error::InvalidText)?;
        let range = 0..backing.len();
        Ok(Self {
            backing: Arc::new(backing),
            range,
        })
    }
    pub fn as_str(&self) -> &str {
        unsafe { std::str::from_utf8_unchecked(&self.backing.as_slice()[self.range.clone()]) }
    }
    pub fn slice(&self, range: Range<usize>) -> Result<Self, Error> {
        if self.as_str().get(range.clone()).is_none() {
            return Err(Error::InvalidText);
        }
        Ok(Self {
            backing: self.backing.clone(),
            range: self.range.start + range.start..self.range.start + range.end,
        })
    }
    pub fn try_append(&mut self, suffix: &str, maximum: usize) -> Result<(), Error> {
        let next = self
            .len()
            .checked_add(suffix.len())
            .filter(|n| *n <= maximum)
            .ok_or(Error::Limit)?;
        if self.range.start == 0
            && self.range.end == self.backing.len()
            && maximum <= self.backing.maximum()
        {
            if let Some(backing) = Arc::get_mut(&mut self.backing) {
                backing.try_append(suffix.as_bytes())?;
                self.range.end = next;
                return Ok(());
            }
        }
        let mut replacement = OwnedBuffer::new(self.backing.quota(), maximum)?;
        replacement.try_append(self.as_bytes())?;
        replacement.try_append(suffix.as_bytes())?;
        *self = Self::from_buffer(replacement)?;
        Ok(())
    }

    pub fn try_replace(&mut self, from: &str, to: &str, maximum: usize) -> Result<(), Error> {
        let count = self.as_str().matches(from).count();
        let length = self.len().checked_sub(count.checked_mul(from.len()).ok_or(Error::Limit)?)
            .and_then(|n| n.checked_add(count.checked_mul(to.len())?))
            .filter(|n| *n <= maximum).ok_or(Error::Limit)?;
        if count == 0 || from == to { return Ok(()); }
        let mut next = OwnedBuffer::new(self.backing.quota(), length)?;
        next.try_reserve_capacity(length)?;
        let mut cursor = 0;
        for (at, matched) in self.as_str().match_indices(from) {
            next.try_append(self.as_bytes().get(cursor..at).ok_or(Error::InvalidText)?)?;
            next.try_append(to.as_bytes())?;
            cursor = at + matched.len();
        }
        next.try_append(&self.as_bytes()[cursor..])?;
        *self = Self::from_buffer(next)?;
        Ok(())
    }
}
impl Deref for ChargedText {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl AsRef<str> for ChargedText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl std::fmt::Debug for ChargedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}
impl std::fmt::Display for ChargedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl PartialEq for ChargedText {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}
impl Eq for ChargedText {}

