mod buffer;
mod list;
mod text;
pub use buffer::OwnedBuffer;
pub use list::OwnedList;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
pub use text::ChargedText;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    pub bytes: usize,
    pub buffers: usize,
}
impl Resources {
    pub fn bytes(bytes: usize) -> Self {
        Self {
            bytes,
            ..Self::default()
        }
    }
    fn checked_add(self, r: Self) -> Option<Self> {
        Some(Self {
            bytes: self.bytes.checked_add(r.bytes)?,
            buffers: self.buffers.checked_add(r.buffers)?,
        })
    }
    fn subtract(self, r: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_sub(r.bytes),
            buffers: self.buffers.saturating_sub(r.buffers),
        }
    }
    fn peak(self, r: Self) -> Self {
        Self {
            bytes: self.bytes.max(r.bytes),
            buffers: self.buffers.max(r.buffers),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Poisoned,
    Allocation,
    InvalidLayout,
    InvalidText,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "managed resource error: {self:?}")
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    pub limit: Resources,
    pub used: Resources,
    pub peak: Resources,
    pub denials: usize,
    pub poisoned: bool,
}
#[derive(Default)]
struct State {
    used: Resources,
    peak: Resources,
}
pub struct Quota {
    limit: Resources,
    state: Mutex<State>,
    denials: AtomicUsize,
    ancestors: Vec<Arc<Quota>>,
}
const MAX_DOMAINS: usize = 32;
pub struct Grant {
    quota: Arc<Quota>,
    resources: Resources,
}
impl Quota {
    pub fn new(limit: Resources) -> Arc<Self> {
        Arc::new(Self {
            limit,
            state: Mutex::new(State::default()),
            denials: AtomicUsize::new(0),
            ancestors: Vec::new(),
        })
    }
    pub fn with_parents(limit: Resources, parents: &[Arc<Self>]) -> Result<Arc<Self>, Error> {
        let mut ancestors: Vec<Arc<Self>> = Vec::new();
        ancestors
            .try_reserve_exact(MAX_DOMAINS - 1)
            .map_err(|_| Error::Allocation)?;
        for parent in parents {
            for node in parent.ancestors.iter().chain(std::iter::once(parent)) {
                if ancestors.iter().any(|old| Arc::ptr_eq(old, node)) {
                    continue;
                }
                if ancestors.len() == MAX_DOMAINS - 1 {
                    return Err(Error::Limit);
                }
                ancestors.push(node.clone());
            }
        }
        Ok(Arc::new(Self {
            limit,
            state: Mutex::new(State::default()),
            denials: AtomicUsize::new(0),
            ancestors,
        }))
    }
    pub fn child(self: &Arc<Self>, limit: Resources) -> Result<Arc<Self>, Error> {
        Self::with_parents(limit, std::slice::from_ref(self))
    }
    fn path(&self) -> ([Option<&Self>; MAX_DOMAINS], usize) {
        let mut nodes = [None; MAX_DOMAINS];
        for (slot, node) in nodes.iter_mut().zip(&self.ancestors) {
            *slot = Some(node.as_ref());
        }
        let count = self.ancestors.len() + 1;
        nodes[count - 1] = Some(self);
        nodes[..count].sort_unstable_by_key(|n| n.unwrap() as *const Self as usize);
        (nodes, count)
    }
    fn denied(&self, error: Error) -> Error {
        let _ = self
            .denials
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            });
        error
    }
    fn denial_from(&self, domain: &Self, error: Error) -> Error {
        if !std::ptr::eq(self, domain) {
            domain.denied(error);
        }
        self.denied(error)
    }
    pub fn try_reserve(self: &Arc<Self>, resources: Resources) -> Result<Grant, Error> {
        self.reserve_accounted(resources)
    }
    pub fn reserve(self: &Arc<Self>, resources: Resources) -> Result<Grant, Error> {
        self.reserve_accounted(resources)
    }
    fn reserve_accounted(self: &Arc<Self>, resources: Resources) -> Result<Grant, Error> {
        let (path, count) = self.path();
        let mut held: [Option<std::sync::MutexGuard<'_, State>>; MAX_DOMAINS] =
            std::array::from_fn(|_| None);
        for i in 0..count {
            let domain = path[i].unwrap();
            held[i] = Some({
                let locked = domain.state.lock();
                locked.map_err(|_| self.denial_from(domain, Error::Poisoned))?
            });
        }
        for i in 0..count {
            held[i]
                .as_ref()
                .unwrap()
                .used
                .checked_add(resources)
                .ok_or_else(|| self.denial_from(path[i].unwrap(), Error::Limit))?;
        }
        for state in held[..count].iter_mut().flatten() {
            let next = state
                .used
                .checked_add(resources)
                .expect("validated under all domain locks");
            state.peak = state.peak.peak(next);
            state.used = next;
        }
        drop(held);
        Ok(Grant {
            quota: self.clone(),
            resources,
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        Snapshot {
            limit: self.limit,
            used: state.used,
            peak: state.peak,
            denials: self.denials.load(Ordering::Relaxed),
            poisoned: self.state.is_poisoned(),
        }
    }
}
impl Drop for Grant {
    fn drop(&mut self) {
        let (path, count) = self.quota.path();
        let mut held: [Option<std::sync::MutexGuard<'_, State>>; MAX_DOMAINS] =
            std::array::from_fn(|_| None);
        for i in 0..count {
            held[i] = Some(
                path[i]
                    .unwrap()
                    .state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
        for state in held[..count].iter_mut().flatten() {
            state.used = state.used.subtract(self.resources);
        }
    }
}

