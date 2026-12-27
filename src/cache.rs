//! # Persistent cache storage
//!
//! RustyPipe caches some information fetched from YouTube: specifically
//! the client versions and the JavaScript code used to deobfuscate the stream URLs.
//! It also holds the client-wide login (cookie and OAuth token), so keep it secret.
//!
//! Without a persistent cache storage, this information would have to be re-fetched
//! with every new instantiation of the client. This would make operation a lot slower,
//! especially with CLI applications. For this reason, persisting the cache between
//! program executions is recommended.
//!
//! Since there are many diferent ways to store this data (Text file, SQL, Redis, etc),
//! RustyPipe allows you to plug in your own cache storage by implementing the
//! [`CacheStorage`] trait.
//!
//! RustyPipe already comes with the [`FileStorage`] implementation which stores
//! the cache as a JSON file.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::error;

use crate::util;

pub(crate) const DEFAULT_CACHE_FILE: &str = "rustypipe_cache.json";

/// Cache storage trait
///
/// RustyPipe has to cache some information fetched from YouTube: specifically
/// the client versions and the JavaScript code used to deobfuscate the stream URLs.
///
/// **Secret:** the data also holds the client-wide login (cookie and OAuth token). Store
/// it where only the user running RustyPipe can read it.
///
/// This trait is used to abstract the cache storage behavior so you can store
/// cache data in your preferred way (File, SQL, Redis, etc).
///
/// The cache is read when building the [`RustyPipe`](crate::client::RustyPipe)
/// client and updated whenever additional data is fetched or a login changes.
pub trait CacheStorage: Sync + Send {
    /// Write the given string to the cache, in place of the previous one
    ///
    /// An error cannot be returned, so log it: a login or logout that is not written
    /// is lost with the next start.
    fn write(&self, data: &str);
    /// Read the string from the cache
    ///
    /// Returns [`None`] when the cache is empty or the reading failed.
    fn read(&self) -> Option<String>;
}

/// [`CacheStorage`] implementation that writes the cache to a JSON file
/// at the given location.
///
/// The cache holds the login, so on Unix only the user running RustyPipe can
/// read the file.
pub struct FileStorage {
    path: PathBuf,
    /// Held while writing: two writes at the same time would mix their data
    write_lock: Mutex<()>,
}

impl FileStorage {
    /// Create a new JSON-file based cache storage
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            write_lock: Mutex::new(()),
        }
    }
}

impl Default for FileStorage {
    fn default() -> Self {
        Self {
            path: Path::new(DEFAULT_CACHE_FILE).into(),
            write_lock: Mutex::new(()),
        }
    }
}

/// Open a file with the given options that only its owner can read
fn open_private(path: &Path, options: &mut OpenOptions) -> Result<File, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    // The mode above only counts for a new file
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Write `data` to a temporary file and put it in place of `path`, so that a
/// crash or a full disk leaves the old cache instead of a cut-off one
fn replace_file(path: &Path, data: &str) -> Result<(), Error> {
    // Follow a symbolic link instead of replacing it
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut temp_name = OsString::from(&target);
    // Nobody can guess the name, and processes in different containers, which may
    // have the same ID, do not share it
    temp_name.push(format!(".{}.tmp", util::random_uuid()));
    let temp_path = PathBuf::from(temp_name);

    // `create_new` does not follow a symbolic link that someone else has put there
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let Ok(mut temp_file) = open_private(&temp_path, &mut options) else {
        // No new files allowed in the folder
        return write_in_place(path, data);
    };
    let written = temp_file.write_all(data.as_bytes());
    drop(temp_file);
    let res = written.and_then(|()| {
        // A file that is mounted on its own (e.g. into a container) cannot be
        // replaced
        fs::rename(&temp_path, &target).or_else(|_| write_in_place(path, data))
    });
    // Fails after a successful rename, as the file is gone then
    let _ = fs::remove_file(&temp_path);
    res
}

fn write_in_place(path: &Path, data: &str) -> Result<(), Error> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    open_private(path, &mut options)?.write_all(data.as_bytes())
}

impl CacheStorage for FileStorage {
    fn write(&self, data: &str) {
        let _guard = self
            .write_lock
            .lock()
            .expect("writing the cache file does not panic");

        if let Err(e) = replace_file(&self.path, data) {
            error!(
                "Could not write cache to file `{}`. Error: {}",
                self.path.to_string_lossy(),
                e
            );
        }
    }

    fn read(&self) -> Option<String> {
        match fs::read_to_string(&self.path) {
            Ok(data) => Some(data),
            // Nothing was stored yet
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => {
                error!(
                    "Could not load cache from file `{}`. Error: {}",
                    self.path.to_string_lossy(),
                    e
                );
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use tracing_test::traced_test;

    use super::*;

    /// The login is gone then, and nothing else says why
    #[test]
    #[traced_test]
    fn a_cache_that_cannot_be_reached_is_logged() {
        let root = env::temp_dir().join(format!("rustypipe-test-cache-read-{}", process::id()));
        fs::create_dir_all(&root).unwrap();
        assert_eq!(FileStorage::new(root.join("missing.json")).read(), None);
        assert!(!logs_contain("Could not load cache"), "no cache yet");

        // Below a file instead of a folder. A folder without permission is alike,
        // but not for root.
        let file = root.join("file");
        fs::write(&file, "").unwrap();
        assert_eq!(FileStorage::new(file.join("cache.json")).read(), None);
        assert!(logs_contain("Could not load cache"));
        fs::remove_dir_all(&root).unwrap();
    }

    /// Another user of a shared folder must not be able to choose the file that is
    /// emptied and filled with the login
    #[cfg(unix)]
    #[test]
    fn a_link_with_a_guessed_temporary_name_is_not_followed() {
        use std::os::unix::fs::symlink;

        let root = env::temp_dir().join(format!("rustypipe-test-cache-link-{}", process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("cache.json");
        let other_file = root.join("other");
        fs::write(&other_file, "other data").unwrap();
        let guessed = root.join(format!("cache.json.{}.tmp", process::id()));
        symlink(&other_file, guessed).unwrap();

        let storage = FileStorage::new(&path);
        storage.write("new cache");
        assert_eq!(fs::read_to_string(&other_file).unwrap(), "other data");
        assert!(
            !fs::symlink_metadata(&path).unwrap().is_symlink(),
            "the cache is a file of its own"
        );
        assert_eq!(storage.read().as_deref(), Some("new cache"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cache_file_is_replaced_and_private() {
        let root = env::temp_dir().join(format!("rustypipe-test-cache-{}", process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("cache.json");
        fs::write(&path, "a longer old cache").unwrap();
        // Still names the old file after it was replaced
        let old_link = root.join("old.json");
        fs::hard_link(&path, &old_link).unwrap();

        let storage = FileStorage::new(&path);
        storage.write("new cache");
        assert_eq!(storage.read().as_deref(), Some("new cache"));
        assert_eq!(
            fs::read_to_string(&old_link).unwrap(),
            "a longer old cache",
            "the old file is replaced, not overwritten"
        );
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            2,
            "no temporary file is left"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner can read the cache");
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
