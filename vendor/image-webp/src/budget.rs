//! Conservative cumulative allocation accounting for one native decode.
use crate::DecodingError;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[derive(Clone, Debug)]
pub(crate) struct DecodeBudget(Arc<AtomicUsize>);

impl DecodeBudget {
    pub(crate) fn new(bytes: usize) -> Self {
        Self(Arc::new(AtomicUsize::new(bytes)))
    }

    pub(crate) fn charge(&self, bytes: usize) -> Result<(), DecodingError> {
        self.0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(bytes)
            })
            .map(|_| ())
            .map_err(|_| DecodingError::MemoryLimitExceeded)
    }

    pub(crate) fn reserve<T>(&self, count: usize) -> Result<Vec<T>, DecodingError> {
        self.charge(
            count
                .checked_mul(std::mem::size_of::<T>())
                .ok_or(DecodingError::MemoryLimitExceeded)?,
        )?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| DecodingError::MemoryLimitExceeded)?;
        Ok(result)
    }

    pub(crate) fn vec<T: Clone>(&self, value: T, count: usize) -> Result<Vec<T>, DecodingError> {
        let mut result = self.reserve(count)?;
        result.resize(count, value);
        Ok(result)
    }
}
