use crate::{Error, Grant, Quota, Resources};
use std::{
    alloc::{alloc, dealloc, Layout},
    ptr::NonNull,
    sync::Arc,
};

fn allocate(layout: Layout) -> Option<NonNull<u8>> {
    NonNull::new(unsafe { alloc(layout) })
}

pub struct OwnedBuffer {
    pointer: NonNull<u8>,
    length: usize,
    capacity: usize,
    layout: Option<Layout>,
    maximum: usize,
    quota: Arc<Quota>,
    grants: Vec<Grant>,
}
unsafe impl Send for OwnedBuffer {}
unsafe impl Sync for OwnedBuffer {}
impl OwnedBuffer {
    pub fn new(quota: Arc<Quota>, maximum: usize) -> Result<Self, Error> {
        Layout::array::<u8>(maximum).map_err(|_| Error::InvalidLayout)?;
        let grant = quota.reserve(Resources {
            bytes: maximum,
            buffers: 1,
        })?;
        Ok(Self {
            pointer: NonNull::dangling(),
            length: 0,
            capacity: 0,
            layout: None,
            maximum,
            quota,
            grants: vec![grant],
        })
    }
    fn widen(&mut self, needed: usize) -> Result<(), Error> {
        if needed <= self.maximum {
            return Ok(());
        }
        let maximum = needed.max(self.maximum.saturating_mul(2));
        Layout::array::<u8>(maximum).map_err(|_| Error::InvalidLayout)?;
        let grant = self.quota.reserve(Resources {
            bytes: maximum - self.maximum,
            ..Default::default()
        })?;
        self.grants.push(grant);
        self.maximum = maximum;
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.length
    }
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
    pub fn capacity(&self) -> usize {
        self.capacity
    }
    pub(crate) fn quota(&self) -> Arc<Quota> {
        self.quota.clone()
    }
    pub(crate) fn maximum(&self) -> usize {
        self.maximum
    }
    pub fn try_reserve_capacity(&mut self, capacity: usize) -> Result<(), Error> {
        self.widen(capacity)?;
        if capacity > self.capacity {
            self.grow(capacity)?;
        }
        Ok(())
    }
    pub fn try_overwrite(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Error> {
        let end = offset
            .checked_add(bytes.len())
            .filter(|end| *end <= self.length)
            .ok_or(Error::Limit)?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.pointer.as_ptr().add(offset),
                end - offset,
            );
        }
        Ok(())
    }
    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.pointer.as_ptr(), self.length) }
    }
    #[inline]
    pub fn try_append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let next = self
            .length
            .checked_add(bytes.len())
            .ok_or(Error::Limit)?;
        self.widen(next)?;
        if next > self.capacity {
            let capacity = next.max(self.capacity.saturating_mul(2)).min(self.maximum);
            self.grow(capacity)?;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.pointer.as_ptr().add(self.length),
                bytes.len(),
            );
        }
        self.length = next;
        Ok(())
    }
    fn grow(&mut self, capacity: usize) -> Result<(), Error> {
        let layout = Layout::array::<u8>(capacity).map_err(|_| Error::InvalidLayout)?;
        let total = capacity
            .checked_add(self.capacity)
            .ok_or(Error::InvalidLayout)?;
        let _overlap = if self.capacity > 0 {
            Some(self.quota.reserve(Resources {
                bytes: total.saturating_sub(self.maximum),
                buffers: 1,
            })?)
        } else {
            None
        };
        let pointer = allocate(layout).ok_or(Error::Allocation)?;
        unsafe {
            std::ptr::copy_nonoverlapping(self.pointer.as_ptr(), pointer.as_ptr(), self.length);
            if let Some(old) = self.layout {
                dealloc(self.pointer.as_ptr(), old);
            }
        }
        self.pointer = pointer;
        self.capacity = capacity;
        self.layout = Some(layout);
        Ok(())
    }
}
impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        if let Some(layout) = self.layout {
            unsafe {
                dealloc(self.pointer.as_ptr(), layout);
            }
        }
    }
}

