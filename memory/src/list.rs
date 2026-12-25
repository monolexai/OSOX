use crate::{Error, Grant, Quota, Resources};
use std::{
    alloc::{alloc, dealloc, Layout},
    ops::{Deref, DerefMut},
    ptr::NonNull,
    sync::Arc,
};

fn allocate<T>(layout: Layout) -> Option<NonNull<T>> {
    NonNull::new(unsafe { alloc(layout) }.cast::<T>())
}

struct Allocation<T> {
    pointer: NonNull<T>,
    layout: Layout,
    _grant: Grant,
}
impl<T> Drop for Allocation<T> {
    fn drop(&mut self) {
        if self.layout.size() != 0 {
            unsafe {
                dealloc(self.pointer.as_ptr().cast(), self.layout);
            }
        }
    }
}
pub struct OwnedList<T> {
    allocation: Allocation<T>,
    length: usize,
    maximum: usize,
}
unsafe impl<T: Send> Send for OwnedList<T> {}
unsafe impl<T: Sync> Sync for OwnedList<T> {}
impl<T> OwnedList<T> {
    pub fn new(quota: Arc<Quota>, maximum: usize) -> Result<Self, Error> {
        let layout = Layout::array::<T>(maximum).map_err(|_| Error::InvalidLayout)?;
        let grant = quota.reserve(Resources {
            bytes: layout.size(),
            buffers: 1,
        })?;
        let pointer = if layout.size() == 0 {
            NonNull::dangling()
        } else {
            allocate(layout).ok_or(Error::Allocation)?
        };
        Ok(Self {
            allocation: Allocation {
                pointer,
                layout,
                _grant: grant,
            },
            length: 0,
            maximum,
        })
    }
    pub fn try_push(&mut self, value: T) -> Result<(), Error> {
        if self.length == self.maximum {
            return Err(Error::Limit);
        }
        unsafe {
            self.allocation
                .pointer
                .as_ptr()
                .add(self.length)
                .write(value);
        }
        self.length += 1;
        Ok(())
    }
    pub fn pop(&mut self) -> Option<T> {
        if self.length == 0 {
            return None;
        }
        self.length -= 1;
        Some(unsafe { self.allocation.pointer.as_ptr().add(self.length).read() })
    }
}
impl<T> Deref for OwnedList<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        unsafe { std::slice::from_raw_parts(self.allocation.pointer.as_ptr(), self.length) }
    }
}
impl<T> DerefMut for OwnedList<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.allocation.pointer.as_ptr(), self.length) }
    }
}
impl<T> Drop for OwnedList<T> {
    fn drop(&mut self) {
        unsafe {
            std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(
                self.allocation.pointer.as_ptr(),
                self.length,
            ));
        }
    }
}
