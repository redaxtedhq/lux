//! Finding a library's media files, and their fingerprints.
//!
//! - Media files are regular files named `*.mkv` or `*.mp4`, ignoring case.
//! - Hidden entries (names starting with `.`) are skipped, directories
//!   included: they're trash folders and the `._` metadata files macOS leaves
//!   on network shares, never media.
//! - Symbolic links are skipped, to files and to directories alike. A link can
//!   lead into another library, outside every library, or around in a loop,
//!   and the same file could be found twice under two paths. The library's
//!   own directory may be a link: that's where the walk starts, not something
//!   it finds.
//!
//! It's plain blocking I/O, meant for a blocking thread: a NAS directory can
//! take a while to list, and nothing here should hold up the async runtime.

use std::ffi::OsStr;
use std::fs::{self, DirEntry, ReadDir};
use std::io;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::media::Fingerprint;
use crate::timestamp::Timestamp;

const MEDIA_EXTENSIONS: [&str; 2] = ["mkv", "mp4"];

/// What a walk found.
#[derive(Debug, Default)]
pub struct Walk {
    /// Sorted by path.
    pub files: Vec<WalkedFile>,
    /// Directories that couldn't be listed and files that couldn't be read,
    /// below the library's directory. Their media files weren't found, so a
    /// library scan with any of these mustn't sweep.
    pub unreadable: Vec<Unreadable>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkedFile {
    pub path: String,
    pub fingerprint: Fingerprint,
}

#[derive(Debug)]
pub struct Unreadable {
    pub path: PathBuf,
    pub error: io::Error,
}

#[derive(Debug, thiserror::Error)]
pub enum WalkError {
    /// The library's own directory couldn't be listed.
    #[error("{0}")]
    Root(#[source] io::Error),

    #[error("cancelled")]
    Cancelled,
}

/// Walks the tree under `root`, calling `on_found` for each media file as it's
/// found. Stops soon after `stop` is cancelled.
pub fn walk(
    root: &Path,
    stop: &CancellationToken,
    mut on_found: impl FnMut(),
) -> Result<Walk, WalkError> {
    let mut walk = Walk::default();
    let mut directories = Vec::new();

    let entries = fs::read_dir(root).map_err(WalkError::Root)?;
    visit(
        root,
        entries,
        stop,
        &mut directories,
        &mut walk,
        &mut on_found,
    )?;

    while let Some(directory) = directories.pop() {
        if stop.is_cancelled() {
            return Err(WalkError::Cancelled);
        }
        match fs::read_dir(&directory) {
            Ok(entries) => visit(
                &directory,
                entries,
                stop,
                &mut directories,
                &mut walk,
                &mut on_found,
            )?,
            // Removed since its parent was listed: there's nothing in it to find.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => walk.unreadable.push(Unreadable {
                path: directory,
                error,
            }),
        }
    }

    walk.files.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(walk)
}

/// Takes in one directory's entries: subdirectories go on `directories` to be
/// visited, media files into `walk`.
fn visit(
    directory: &Path,
    entries: ReadDir,
    stop: &CancellationToken,
    directories: &mut Vec<PathBuf>,
    walk: &mut Walk,
    on_found: &mut impl FnMut(),
) -> Result<(), WalkError> {
    for entry in entries {
        if stop.is_cancelled() {
            return Err(WalkError::Cancelled);
        }

        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                // The listing broke off partway.
                walk.unreadable.push(Unreadable {
                    path: directory.to_owned(),
                    error,
                });
                return Ok(());
            }
        };

        match found(&entry) {
            Ok(Found::Directory) => directories.push(entry.path()),
            Ok(Found::MediaFile(file)) => {
                walk.files.push(file);
                on_found();
            }
            Ok(Found::Nothing) => {}
            // Removed since the directory was listed: it isn't there to find.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => walk.unreadable.push(Unreadable {
                path: entry.path(),
                error,
            }),
        }
    }

    Ok(())
}

enum Found {
    Directory,
    MediaFile(WalkedFile),
    Nothing,
}

fn found(entry: &DirEntry) -> io::Result<Found> {
    let name = entry.file_name();
    if name.as_encoded_bytes().starts_with(b".") {
        return Ok(Found::Nothing);
    }

    // Neither of these follows a symbolic link: a link is its own type.
    let file_type = entry.file_type()?;
    if file_type.is_dir() {
        return Ok(Found::Directory);
    }
    if !file_type.is_file() || !is_media(&name) {
        return Ok(Found::Nothing);
    }

    let path = entry.path();
    let Some(text) = path.to_str() else {
        // Paths are stored as text. Linux allows any bytes in a name, but
        // shares are written as UTF-8 in practice.
        tracing::warn!(path = %path.display(), "skipped a file whose path isn't valid UTF-8");
        return Ok(Found::Nothing);
    };

    let metadata = entry.metadata()?;
    let fingerprint = Fingerprint {
        size_bytes: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
        modified_at: Timestamp::from_system_time(metadata.modified()?),
    };

    Ok(Found::MediaFile(WalkedFile {
        path: text.to_owned(),
        fingerprint,
    }))
}

fn is_media(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            MEDIA_EXTENSIONS
                .iter()
                .any(|media| extension.eq_ignore_ascii_case(media))
        })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    fn touch(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn paths(walk: &Walk, root: &Path) -> Vec<String> {
        walk.files
            .iter()
            .map(|file| {
                Path::new(&file.path)
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect()
    }

    fn walk_all(root: &Path) -> Walk {
        walk(root, &CancellationToken::new(), || {}).unwrap()
    }

    #[test]
    fn test_finds_media_files_at_any_depth_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("b.mkv"), "1");
        touch(&root.join("Alien (1979)/Alien.MKV"), "22");
        touch(&root.join("Shows/S01/E01.mp4"), "333");
        touch(&root.join("Shows/S01/notes.txt"), "");
        touch(&root.join("Shows/S01/E01.srt"), "");
        touch(&root.join("mkv"), "");
        fs::create_dir_all(root.join("Empty")).unwrap();

        let found = AtomicU32::new(0);
        let walk = walk(root, &CancellationToken::new(), || {
            found.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();

        assert_eq!(
            paths(&walk, root),
            ["Alien (1979)/Alien.MKV", "Shows/S01/E01.mp4", "b.mkv"]
        );
        assert_eq!(found.load(Ordering::Relaxed), 3);
        assert!(walk.unreadable.is_empty(), "{:?}", walk.unreadable);
        // Paths are absolute, under the root as given.
        assert_eq!(
            walk.files[2].path,
            format!("{}/b.mkv", root.to_str().unwrap())
        );
    }

    #[test]
    fn test_fingerprints_are_size_and_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("movie.mkv");
        touch(&path, "12345");
        let mtime = fs::metadata(&path).unwrap().modified().unwrap();

        let walk = walk_all(dir.path());

        assert_eq!(
            walk.files[0].fingerprint,
            Fingerprint {
                size_bytes: 5,
                modified_at: Timestamp::from_system_time(mtime),
            }
        );
    }

    #[test]
    fn test_hidden_entries_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("movie.mkv"), "");
        touch(&root.join("._movie.mkv"), "");
        touch(&root.join(".Trash/old.mkv"), "");

        assert_eq!(paths(&walk_all(root), root), ["movie.mkv"]);
    }

    #[test]
    fn test_symbolic_links_are_skipped_but_the_root_may_be_one() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        let elsewhere = dir.path().join("elsewhere");
        touch(&library.join("movie.mkv"), "");
        touch(&elsewhere.join("other.mkv"), "");
        symlink(&elsewhere, library.join("linked-directory")).unwrap();
        symlink(elsewhere.join("other.mkv"), library.join("linked.mkv")).unwrap();
        // A loop, which following links would never finish.
        symlink(&library, library.join("loop")).unwrap();

        assert_eq!(paths(&walk_all(&library), &library), ["movie.mkv"]);

        let alias = dir.path().join("alias");
        symlink(&library, &alias).unwrap();
        assert_eq!(paths(&walk_all(&alias), &alias), ["movie.mkv"]);
    }

    #[test]
    fn test_an_unreadable_directory_is_reported_not_skipped_silently() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("movie.mkv"), "");
        touch(&root.join("Locked/hidden.mkv"), "");
        let locked = root.join("Locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let walk = walk_all(root);
        // Root ignores permissions (as in some CI containers), and there's
        // nothing to check then.
        let readable_anyway = fs::read_dir(&locked).is_ok();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable_anyway {
            return;
        }

        assert_eq!(paths(&walk, root), ["movie.mkv"]);
        assert_eq!(walk.unreadable.len(), 1);
        assert_eq!(walk.unreadable[0].path, locked);
        assert_eq!(
            walk.unreadable[0].error.kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn test_a_missing_or_unreadable_root_is_an_error() {
        let dir = tempfile::tempdir().unwrap();

        let missing = walk(&dir.path().join("nope"), &CancellationToken::new(), || {});
        assert!(
            matches!(&missing, Err(WalkError::Root(error)) if error.kind() == io::ErrorKind::NotFound),
            "{missing:?}"
        );

        let file = dir.path().join("file.mkv");
        touch(&file, "");
        let not_a_directory = walk(&file, &CancellationToken::new(), || {});
        assert!(
            matches!(not_a_directory, Err(WalkError::Root(_))),
            "{not_a_directory:?}"
        );
    }

    #[test]
    fn test_an_empty_directory_is_an_empty_walk() {
        let dir = tempfile::tempdir().unwrap();

        let walk = walk_all(dir.path());

        assert!(walk.files.is_empty());
        assert!(walk.unreadable.is_empty());
    }

    #[test]
    fn test_a_cancelled_walk_stops() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("movie.mkv"), "");
        let stop = CancellationToken::new();
        stop.cancel();

        let result = walk(dir.path(), &stop, || {});

        assert!(matches!(result, Err(WalkError::Cancelled)), "{result:?}");
    }
}
