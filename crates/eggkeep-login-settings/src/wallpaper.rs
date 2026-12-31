//! Keeps the wallpaper of the login screen: copies a picture from a file that the caller opened to one fixed place.
//!
//! The picture comes as an open file and never as a name, so nobody can have this service read a file that they may
//! not read themselves. It is not decoded here; the login screen does that, under an account without rights.
//!
//! C4 component: `wallpaperStore`

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The most bytes a wallpaper may have: 20 MB. A photo of a phone has less.
pub const LIMIT: u64 = 20 * 1000 * 1000;

/// The name of the wallpaper in the service's folder.
const NAME: &str = "wallpaper";

/// Why a wallpaper was not taken.
#[derive(Debug)]
pub enum Refused {
    /// The open file is not an ordinary file, or does not begin as a PNG or JPEG picture does.
    NotAPicture,
    /// It has more than [`LIMIT`] bytes.
    TooLarge,
    /// It could not be read or written.
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Whether `head`, the first bytes of a file, are those of a PNG or a JPEG picture.
#[must_use]
pub fn is_picture(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n") || head.starts_with(b"\xff\xd8\xff")
}

/// The folder that holds the wallpaper; systemd makes it for the service, and everybody may read it.
#[derive(Clone, Debug)]
pub struct Store {
    /// The folder.
    folder: PathBuf,
}

impl Store {
    /// The store in `folder`.
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// Where the wallpaper is, or would be.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.folder.join(NAME)
    }

    /// Whether there is a wallpaper.
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.path().is_file()
    }

    /// Copies the picture in the open file `from` and makes it the wallpaper in one step, so that the login screen
    /// never sees half of one (`a_refused_picture_leaves_the_old_one`).
    ///
    /// # Errors
    ///
    /// [`Refused`], and then the earlier wallpaper stays.
    pub fn set(&self, mut from: File) -> Result<(), Refused> {
        // A pipe or a device could keep the service waiting for ever.
        let about = from.metadata()?;
        if !about.is_file() {
            return Err(Refused::NotAPicture);
        }
        if about.len() > LIMIT {
            return Err(Refused::TooLarge);
        }
        let mut head = [0; 8];
        let read = from.read_at(&mut head, 0)?;
        if !is_picture(&head[..read]) {
            return Err(Refused::NotAPicture);
        }
        // Whoever handed the file over may have read some of it.
        from.seek(SeekFrom::Start(0))?;
        let new = self.folder.join(".wallpaper.new");
        let result = copy(from, &new).and_then(|()| Ok(fs::rename(&new, self.path())?));
        if result.is_err() {
            let _ = fs::remove_file(&new);
        }
        result
    }

    /// Takes the wallpaper away. No wallpaper is no failure.
    ///
    /// # Errors
    ///
    /// When the file is there and cannot be removed.
    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_file(self.path()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Copies `from` to a new file at `to`, readable by everybody, and counts the bytes again: the file may grow while it
/// is read.
fn copy(from: File, to: &Path) -> Result<(), Refused> {
    let _ = fs::remove_file(to);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(to)?;
    let copied = io::copy(&mut from.take(LIMIT + 1), &mut out)?;
    if copied > LIMIT {
        return Err(Refused::TooLarge);
    }
    // The unit's umask would take the others' right to read away.
    out.set_permissions(Permissions::from_mode(0o644))?;
    out.flush()?;
    Ok(out.sync_all()?)
}

#[cfg(test)]
mod tests;
