//! Keeps two downloads from writing the same files

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

/// Paths that are being downloaded to
#[derive(Default)]
pub(crate) struct ActivePaths(Mutex<HashSet<PathBuf>>);

/// Exclusive use of a path until dropped
pub(crate) struct Reservation<'a> {
    active: &'a ActivePaths,
    path: PathBuf,
}

impl ActivePaths {
    /// Reserve a path, `None` if it is in use
    pub(crate) fn reserve(&self, path: PathBuf) -> Option<Reservation<'_>> {
        self.0
            .lock()
            .expect("no code panics while holding the lock")
            .insert(path.clone())
            .then(|| Reservation { active: self, path })
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        // A poisoned lock means a bug that `reserve` reports; a second panic here would abort
        if let Ok(mut paths) = self.active.0.lock() {
            paths.remove(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_is_reserved_once() {
        let active = ActivePaths::default();
        let first = active.reserve(PathBuf::from("a"));
        assert!(first.is_some(), "the path is free");
        assert!(
            active.reserve(PathBuf::from("a")).is_none(),
            "the path is in use"
        );
        drop(first);
        assert!(
            active.reserve(PathBuf::from("a")).is_some(),
            "the path is free again"
        );
    }
}
