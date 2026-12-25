use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    File(PathBuf),
    Dir(PathBuf),
}

impl Target {
    fn matches(&self, path: &Path) -> bool {
        match self {
            Self::File(file) => path == file,
            Self::Dir(dir) => path == dir || path.parent() == Some(dir.as_path()),
        }
    }
}

struct Registration {
    dir: PathBuf,
    target: Target,
    wake: Wake,
}

#[derive(Default)]
struct Registrations {
    next: u64,
    by_id: HashMap<u64, Registration>,
}

struct Watched {
    dirs: HashMap<PathBuf, usize>,
    idle: BTreeSet<PathBuf>,
    flushing: bool,
}

const IDLE_FLUSH_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

struct Native {
    watcher: Mutex<RecommendedWatcher>,
    watched: Mutex<Watched>,
    registrations: Arc<Mutex<Registrations>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn native() -> Option<&'static Native> {
    static NATIVE: OnceLock<Option<Native>> = OnceLock::new();
    NATIVE
        .get_or_init(|| {
            let registrations: Arc<Mutex<Registrations>> = Arc::default();
            let heard = Arc::clone(&registrations);
            let watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
                for wake in wakes_for(&heard, &result) {
                    wake();
                }
            })
            .ok()?;
            Some(Native {
                watcher: Mutex::new(watcher),
                watched: Mutex::new(Watched {
                    dirs: HashMap::new(),
                    idle: BTreeSet::new(),
                    flushing: false,
                }),
                registrations,
            })
        })
        .as_ref()
}

fn read_only(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Access(access) if *access != AccessKind::Close(AccessMode::Write))
}

fn wakes_for(registrations: &Mutex<Registrations>, result: &notify::Result<Event>) -> Vec<Wake> {
    let registrations = lock(registrations);
    let every = |registrations: &Registrations| {
        registrations.by_id.values().map(|registration| Arc::clone(&registration.wake)).collect()
    };
    match result {
        Ok(event) if !event.need_rescan() && read_only(&event.kind) => Vec::new(),
        Ok(event) if !event.need_rescan() => registrations
            .by_id
            .values()
            .filter(|registration| event.paths.iter().any(|path| registration.target.matches(path)))
            .map(|registration| Arc::clone(&registration.wake))
            .collect(),
        _ => every(&registrations),
    }
}

fn resolve(path: &Path) -> Option<(PathBuf, Target)> {
    if fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        let dir = fs::canonicalize(path).ok()?;
        return Some((dir.clone(), Target::Dir(dir)));
    }
    let name = path.file_name()?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let dir = fs::canonicalize(parent).ok()?;
    Some((dir.clone(), Target::File(dir.join(name))))
}

pub(crate) struct NativeWatch {
    id: u64,
}

impl Drop for NativeWatch {
    fn drop(&mut self) {
        if let Some(native) = native() {
            native.disarm(self.id);
        }
    }
}

pub(crate) fn arm(path: &Path, wake: Wake) -> Option<NativeWatch> {
    let (dir, target) = resolve(path)?;
    let id = native()?.arm(dir, target, wake)?;
    Some(NativeWatch { id })
}

impl Native {
    fn arm(&self, dir: PathBuf, target: Target, wake: Wake) -> Option<u64> {
        let restarted = {
            let mut watcher = lock(&self.watcher);
            let fresh = {
                let mut watched = lock(&self.watched);
                let count = watched.dirs.get(&dir).copied().unwrap_or(0);
                count == 0 && !watched.idle.remove(&dir)
            };
            if fresh && watcher.watch(&dir, RecursiveMode::NonRecursive).is_err() {
                drop(watcher);
                self.wake_all();
                return None;
            }
            *lock(&self.watched).dirs.entry(dir.clone()).or_insert(0) += 1;
            fresh
        };
        let id = {
            let mut registrations = lock(&self.registrations);
            registrations.next += 1;
            let id = registrations.next;
            registrations.by_id.insert(id, Registration { dir, target, wake });
            id
        };
        if restarted {
            self.wake_all();
        }
        Some(id)
    }

    fn disarm(&'static self, id: u64) {
        let Some(registration) = lock(&self.registrations).by_id.remove(&id) else {
            return;
        };
        let schedule = {
            let mut watched = lock(&self.watched);
            match watched.dirs.get(&registration.dir).copied() {
                Some(1) => {
                    watched.dirs.remove(&registration.dir);
                    watched.idle.insert(registration.dir.clone());
                    !std::mem::replace(&mut watched.flushing, true)
                }
                Some(count) => {
                    watched.dirs.insert(registration.dir.clone(), count - 1);
                    false
                }
                None => false,
            }
        };
        if schedule {
            let flushed = std::thread::Builder::new()
                .name("ox-wake-unwatch".into())
                .spawn(move || {
                    std::thread::sleep(IDLE_FLUSH_DELAY);
                    self.flush_idle();
                });
            if flushed.is_err() {
                self.flush_idle();
            }
        }
    }

    fn flush_idle(&self) {
        let restarted = {
            let mut watcher = lock(&self.watcher);
            let idle = {
                let mut watched = lock(&self.watched);
                watched.flushing = false;
                std::mem::take(&mut watched.idle)
            };
            if idle.is_empty() {
                false
            } else {
                let mut paths = watcher.paths_mut();
                for dir in &idle {
                    let _ = paths.remove(dir);
                }
                let _ = paths.commit();
                true
            }
        };
        if restarted {
            self.wake_all();
        }
    }

    fn wake_all(&self) {
        let wakes: Vec<Wake> = lock(&self.registrations)
            .by_id
            .values()
            .map(|registration| Arc::clone(&registration.wake))
            .collect();
        for wake in wakes {
            wake();
        }
    }
}
