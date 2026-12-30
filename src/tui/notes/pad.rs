use std::fs::{self, File, TryLockError};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::time::{Duration, Instant};

/// A stopped window can hold the lock, and it must not hang this one.
const LOCK_WAIT: Duration = Duration::from_secs(1);
const LOCK_RETRY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Persist {
    Skipped,
    Written,
    /// Written, with a change from another window that the user should know of.
    Merged(&'static str),
    Blocked,
    Failed(String),
}

#[derive(Debug)]
pub struct Guarded<T> {
    value: T,
    saved: Option<T>,
    warned: bool,
}

impl<T: Clone + Default> Default for Guarded<T> {
    fn default() -> Self {
        Self::loaded(T::default())
    }
}

impl<T: Clone> Guarded<T> {
    pub fn loaded(value: T) -> Self {
        Self {
            saved: Some(value.clone()),
            value,
            warned: false,
        }
    }

    pub fn unreadable() -> Self
    where
        T: Default,
    {
        Self {
            value: T::default(),
            saved: None,
            warned: false,
        }
    }

    pub fn blocked(&self) -> bool {
        self.saved.is_none()
    }
}

impl<T: Clone + PartialEq> Guarded<T> {
    #[cfg(test)]
    pub fn is_dirty(&self) -> bool {
        matches!(&self.saved, Some(saved) if saved != &self.value)
    }

    /// Writes the value with what other windows saved since this one last read
    /// the file. `merge` gets the last saved value, this one and the one on disk.
    pub fn persist_with(
        &mut self,
        path: &Path,
        parse: impl FnOnce(&str) -> Option<T>,
        merge: impl FnOnce(&T, &T, &T) -> (T, Option<&'static str>),
        write: impl FnOnce(&T) -> Result<(), String>,
    ) -> Persist {
        let Some(saved) = &self.saved else {
            if self.warned {
                return Persist::Skipped;
            }
            self.warned = true;
            return Persist::Blocked;
        };
        if saved == &self.value {
            return Persist::Skipped;
        }
        let _lock = match lock_beside(path) {
            Ok(lock) => lock,
            Err(err) => return Persist::Failed(err),
        };
        let (merged, notice) = match read_stored(path, parse) {
            Stored::Value(theirs) => merge(saved, &self.value, &theirs),
            // A removed file is not another window deleting every record.
            Stored::Missing => (self.value.clone(), None),
            Stored::Unreadable => return Persist::Blocked,
        };
        if let Err(err) = write(&merged) {
            return Persist::Failed(err);
        }
        self.saved = Some(merged.clone());
        self.value = merged;
        notice.map_or(Persist::Written, Persist::Merged)
    }
}

/// Locks a file next to `path`, because a save replaces `path` itself.
/// `None` where the file system has no locks: a save must still work there.
fn lock_beside(path: &Path) -> Result<Option<File>, String> {
    let Some(name) = path.file_name() else {
        return Ok(None);
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let lock_path = path.with_file_name(format!(".{}.lock", name.to_string_lossy()));
    let Ok(file) = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
    else {
        return Ok(None);
    };
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(TryLockError::WouldBlock) => {
                return Err("another window is still saving".to_string());
            }
            Err(TryLockError::Error(_)) => return Ok(None),
        }
    }
}

impl<T> Deref for Guarded<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Guarded<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

enum Stored<T> {
    Missing,
    Unreadable,
    Value(T),
}

/// A blank file or an empty object. Neither says that there are no records.
fn says_nothing(raw: &str) -> bool {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{feff}')
        .take(3)
        .collect();
    matches!(text.as_str(), "" | "{}")
}

fn read_stored<T>(path: &Path, parse: impl FnOnce(&str) -> Option<T>) -> Stored<T> {
    match fs::read_to_string(path) {
        Ok(raw) if says_nothing(&raw) => Stored::Missing,
        Ok(raw) => parse(&raw).map_or(Stored::Unreadable, Stored::Value),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Stored::Missing,
        Err(_) => Stored::Unreadable,
    }
}

pub fn load_guarded<T: Clone + Default>(
    path: &Path,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Guarded<T> {
    match read_stored(path, parse) {
        Stored::Value(value) => Guarded::loaded(value),
        Stored::Missing => Guarded::default(),
        Stored::Unreadable => Guarded::unreadable(),
    }
}
