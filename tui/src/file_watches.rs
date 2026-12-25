use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf, sync::{mpsc, Arc}, thread, time::Duration};

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Watches {
    sender: Option<mpsc::SyncSender<crate::file_wake::WhenEvent>>,
    pub(crate) watches: BTreeMap<PathBuf, (crate::file_wake::Watch, Option<(u64, u64)>, Option<(PathBuf, Option<(u64, u64)>)>)>,
    refused: bool,
    poll: Duration,
}

impl Watches {
    pub(crate) fn new(name: &str, poll: Duration, wake: Wake) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<crate::file_wake::WhenEvent>(64);
        let started = thread::Builder::new().name(name.into()).spawn(move || {
            while receiver.recv().is_ok() {
                while receiver.try_recv().is_ok() {}
                wake();
            }
        });
        Self { sender: started.is_ok().then_some(sender), watches: BTreeMap::new(), refused: false, poll }
    }

    pub(crate) fn track(&mut self, paths: BTreeSet<PathBuf>) {
        let Some(sender) = self.sender.as_ref() else { return };
        let unwanted: Vec<PathBuf> = self.watches.keys().filter(|path| !paths.contains(*path)).cloned().collect();
        let mut ended = Vec::new();
        for path in unwanted { ended.extend(self.watches.remove(&path)); }
        let mut stale = BTreeSet::new();
        let mut moved = BTreeSet::new();
        for (path, (watch, identity, directory)) in &self.watches {
            let now = watched_directory(path);
            if watch.is_finished() || *identity != identity_of(path) || *directory != now {
                moved.insert(path.clone());
                stale.extend(directory.clone().map(|(directory, _)| directory));
                stale.extend(now.map(|(directory, _)| directory));
            }
        }
        let restarted: Vec<PathBuf> = self.watches.iter()
            .filter(|(path, (_, _, directory))| moved.contains(*path)
                || directory.as_ref().is_some_and(|(directory, _)| stale.contains(directory)))
            .map(|(path, _)| path.clone()).collect();
        for path in restarted { ended.extend(self.watches.remove(&path)); }
        end_off_thread(ended);
        self.refused = false;
        for path in paths {
            if self.watches.contains_key(&path) { continue; }
            let (identity, directory) = (identity_of(&path), watched_directory(&path));
            let mut spec = crate::file_wake::FileWakeSpec::new(path.clone());
            spec.poll = self.poll;
            match crate::file_wake::subscribe_file_into(spec, sender.clone()) {
                Ok(watch) => { self.watches.insert(path, (watch, identity, directory)); }
                Err(_) => self.refused = true,
            }
        }
    }

    pub(crate) fn complete(&self) -> bool {
        self.sender.is_some() && !self.refused && !self.watches.is_empty()
            && self.watches.values().all(|(watch, _, _)| !watch.is_finished())
    }
}

const END_WAIT: Duration = Duration::from_millis(250);

fn end_off_thread(watches: Vec<(crate::file_wake::Watch, Option<(u64, u64)>, Option<(PathBuf, Option<(u64, u64)>)>)>) {
    if watches.is_empty() { return; }
    let (done, finished) = mpsc::sync_channel::<()>(1);
    let spawned = thread::Builder::new().name("ox-watch-end".into()).spawn(move || {
        drop(watches);
        let _ = done.send(());
    });
    if spawned.is_ok() { let _ = finished.recv_timeout(END_WAIT); }
}

pub(crate) fn watched_directory(path: &std::path::Path) -> Option<(PathBuf, Option<(u64, u64)>)> {
    let directory = if std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        std::fs::canonicalize(path).ok()?
    } else {
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        std::fs::canonicalize(parent).ok()?
    };
    let identity = identity_of(&directory);
    Some((directory, identity))
}

pub(crate) fn identity_of(path: &std::path::Path) -> Option<(u64, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let created = metadata.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some((created.as_secs(), u64::from(created.subsec_nanos())))
    }
}


