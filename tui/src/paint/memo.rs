use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};

pub(super) const LONGEST: usize = 4096;

const PER_GENERATION: usize = 1024;

const PER_GENERATION_BYTES: usize = 1 << 20;

pub(super) trait Weight {
    fn weight(&self) -> usize;
}

impl Weight for String {
    fn weight(&self) -> usize {
        self.len()
    }
}

impl Weight for usize {
    fn weight(&self) -> usize {
        0
    }
}

pub(super) struct Memo<V> {
    hasher: RandomState,
    current: HashMap<u64, (Box<str>, usize, V)>,
    current_bytes: usize,
    previous: HashMap<u64, (Box<str>, usize, V)>,
}

impl<V: Clone + Weight> Memo<V> {
    pub(super) fn new() -> Self {
        Self { hasher: RandomState::new(), current: HashMap::new(), current_bytes: 0, previous: HashMap::new() }
    }

    fn key(&self, text: &str, width: usize) -> u64 {
        let mut hasher = self.hasher.build_hasher();
        text.hash(&mut hasher);
        width.hash(&mut hasher);
        hasher.finish()
    }

    fn get(&mut self, key: u64, text: &str, width: usize) -> Option<V> {
        if let Some((kept, kept_width, value)) = self.current.get(&key) {
            return (**kept == *text && *kept_width == width).then(|| value.clone());
        }
        let (kept, kept_width, value) = self.previous.remove(&key)?;
        if *kept != *text || kept_width != width {
            return None;
        }
        let answer = value.clone();
        self.insert(key, kept, kept_width, value);
        Some(answer)
    }

    fn insert(&mut self, key: u64, text: Box<str>, width: usize, value: V) {
        let bytes = text.len() + value.weight();
        if self.current.len() >= PER_GENERATION || self.current_bytes + bytes > PER_GENERATION_BYTES {
            self.previous = std::mem::take(&mut self.current);
            self.current_bytes = 0;
        }
        self.current_bytes += bytes;
        if let Some((old, _, old_value)) = self.current.insert(key, (text, width, value)) {
            self.current_bytes -= old.len() + old_value.weight();
        }
    }
}

pub(super) fn through<V: Clone + Weight>(
    memo: &'static std::thread::LocalKey<std::cell::RefCell<Memo<V>>>,
    text: &str,
    width: usize,
    compute: impl FnOnce() -> V,
) -> V {
    if text.len() > LONGEST {
        return compute();
    }
    let found = memo.with(|memo| {
        let mut memo = memo.borrow_mut();
        let key = memo.key(text, width);
        (key, memo.get(key, text, width))
    });
    if let (_, Some(value)) = found {
        return value;
    }
    let value = compute();
    memo.with(|memo| memo.borrow_mut().insert(found.0, text.into(), width, value.clone()));
    value
}

