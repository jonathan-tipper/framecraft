//! In-process change detection, not authentication. Never serialised.
use std::{
    fs::{self, File, Metadata},
    hash::{DefaultHasher, Hasher},
    io::{Read, Seek},
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    #[cfg(unix)]
    id: (u64, u64),
    len: u64,
    modified: SystemTime,
}
impl Stamp {
    fn read(meta: Metadata) -> std::io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() || meta.len() > 512 * 1024 * 1024 {
            return Err(std::io::Error::other(
                "Expected a regular file of at most 512 MiB.",
            ));
        }
        Ok(Self {
            #[cfg(unix)]
            id: (meta.dev(), meta.ino()),
            len: meta.len(),
            modified: meta.modified()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileRevision {
    stamp: Stamp,
    fingerprint: u64,
}

impl FileRevision {
    pub(crate) fn read(mut file: &File) -> std::io::Result<Self> {
        let stamp = Stamp::read(file.metadata()?)?;
        file.rewind()?;
        let mut hash = DefaultHasher::new();
        let mut remaining = stamp.len;
        let mut buffer = [0; 32 * 1024];
        while remaining > 0 {
            let n = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..n])?;
            hash.write(&buffer[..n]);
            remaining -= n as u64;
        }
        file.rewind()?;
        if stamp != Stamp::read(file.metadata()?)? {
            return Err(std::io::Error::other("File changed during reading."));
        }
        Ok(Self {
            stamp,
            fingerprint: hash.finish(),
        })
    }
    pub(crate) fn matches_path(&self, path: &Path) -> bool {
        fs::symlink_metadata(path)
            .and_then(Stamp::read)
            .is_ok_and(|s| s == self.stamp)
    }
    // Keep the lock on the exact file until publication or directory sync finishes.
    // Another Framecraft instance must acquire it and recheck after taking it.
    pub(crate) fn guard(&self, path: &Path) -> Result<File, String> {
        let conflict="The file changed, moved or is in use. Your edits are intact. Use Save Document As… to keep a separate copy.";
        if !self.matches_path(path) {
            return Err(conflict.into());
        }
        let file = File::open(path).map_err(|_| conflict)?;
        file.try_lock().map_err(|_| conflict)?;
        if Self::read(&file).map_err(|_| conflict)? != *self || !self.matches_path(path) {
            return Err(conflict.into());
        }
        Ok(file)
    }
}
