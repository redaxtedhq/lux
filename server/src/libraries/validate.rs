//! The rules a library's fields follow, checked before every save.
//!
//! - A name is trimmed, non-empty, at most [`MAX_NAME_CHARS`] characters, free
//!   of control characters, and unique ignoring case (full Unicode case
//!   folding, so "Straße" and "STRASSE" are the same name).
//! - A path is normalized: absolute, no `.` components, no repeated or
//!   trailing slashes. Leading whitespace is dropped, but nothing else: a
//!   directory's name may end with a space. `..` is refused rather than resolved, since
//!   what it means depends on symlinks. The filesystem root is refused.
//! - Libraries can't nest: a path can't equal, contain or sit inside another
//!   library's path. Compared component by component, so `/media/movies` and
//!   `/media/movies-4k` don't overlap. When the directory is checked (below),
//!   it's compared again with symbolic links resolved, so `/media/films`, a
//!   link to `/mnt/disk1/movies`, overlaps a library at `/mnt/disk1/movies`.
//! - An enabled library's directory must exist and be readable when it's
//!   added, moved or enabled. A disabled library's needn't, so one can be set
//!   up before its share is mounted, and an enabled one can be renamed while
//!   its share is down.

use std::io;

use unicase::UniCase;

use super::{Library, LibraryFields, is_inside};
use crate::ids::LibraryId;
use crate::validation::FieldErrors;

/// Field names, as in the API.
pub const NAME: &str = "name";
pub const PATH: &str = "path";

/// A name is a label for lists and headings.
pub const MAX_NAME_CHARS: usize = 100;

/// Linux's `PATH_MAX`.
pub const MAX_PATH_BYTES: usize = 4096;

/// Returns the fields to save, normalized, or what's wrong with them.
///
/// `all` is every library; `current` is the one being edited, if any, and is
/// skipped when looking for conflicts.
pub async fn check(
    fields: &LibraryFields,
    all: &[Library],
    current: Option<&Library>,
) -> Result<LibraryFields, FieldErrors> {
    let mut errors = FieldErrors::new();

    let name = normalize_name(&fields.name).unwrap_or_else(|message| {
        errors.add(NAME, message);
        String::new()
    });
    let path = normalize_path(&fields.path).unwrap_or_else(|message| {
        errors.add(PATH, message);
        String::new()
    });
    let normalized = LibraryFields {
        name,
        path,
        is_enabled: fields.is_enabled,
    };

    add_conflicts(
        &normalized,
        all,
        current.map(|current| current.id),
        &mut errors,
    );

    let needs_directory = normalized.is_enabled
        && current.is_none_or(|current| current.path != normalized.path || !current.is_enabled);
    if needs_directory
        && !errors.contains(PATH)
        && let Err(message) = check_directory(&normalized.path).await
    {
        errors.add(PATH, message);
    }

    if needs_directory
        && !errors.contains(PATH)
        && let Some(message) =
            resolved_conflict(&normalized.path, all, current.map(|current| current.id)).await
    {
        errors.add(PATH, message);
    }

    errors.into_result(normalized)
}

/// The part of [`check`] that depends on the other libraries, for fields it
/// has already normalized. Saving runs it again inside the write's
/// transaction, so a concurrent save can't slip a conflict in between.
pub fn check_conflicts(
    fields: &LibraryFields,
    all: &[Library],
    current: Option<LibraryId>,
) -> Result<(), FieldErrors> {
    let mut errors = FieldErrors::new();
    add_conflicts(fields, all, current, &mut errors);

    errors.into_result(())
}

/// Skips fields that already have an error.
fn add_conflicts(
    fields: &LibraryFields,
    all: &[Library],
    current: Option<LibraryId>,
    errors: &mut FieldErrors,
) {
    let others: Vec<&Library> = all
        .iter()
        .filter(|library| current != Some(library.id))
        .collect();

    if !errors.contains(NAME)
        && let Some(message) = name_conflict(&fields.name, &others)
    {
        errors.add(NAME, message);
    }
    if !errors.contains(PATH)
        && let Some(message) = path_conflict(&fields.path, &others)
    {
        errors.add(PATH, message);
    }
}

fn normalize_name(input: &str) -> Result<String, String> {
    let name = input.trim();

    if name.is_empty() {
        return Err("Give the library a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "Keep the name to {MAX_NAME_CHARS} characters or fewer."
        ));
    }
    if name.chars().any(char::is_control) {
        return Err("A name can't contain control characters, such as line breaks.".into());
    }

    Ok(name.to_owned())
}

fn normalize_path(input: &str) -> Result<String, String> {
    // Only leading whitespace goes: no absolute path starts with it, but a
    // directory's name may well end with a space.
    let input = input.trim_start();

    if input.is_empty() {
        return Err("Enter the directory's path.".into());
    }
    if !input.starts_with('/') {
        return Err("Enter an absolute path, starting with /.".into());
    }
    if input.contains('\0') {
        return Err("A path can't contain a NUL character.".into());
    }

    let mut components = Vec::new();
    for component in input.split('/') {
        match component {
            "" | "." => {}
            ".." => return Err("Enter the path without “..” components.".into()),
            component => components.push(component),
        }
    }

    if components.is_empty() {
        return Err("Choose a directory, not the whole filesystem.".into());
    }

    let path = format!("/{}", components.join("/"));
    if path.len() > MAX_PATH_BYTES {
        return Err(format!("Paths can be at most {MAX_PATH_BYTES} bytes long."));
    }

    Ok(path)
}

fn name_conflict(name: &str, others: &[&Library]) -> Option<String> {
    let folded = UniCase::new(name);

    others
        .iter()
        .find(|library| UniCase::new(library.name.as_str()) == folded)
        .map(|library| format!("Another library is already named “{}”.", library.name))
}

fn path_conflict(path: &str, others: &[&Library]) -> Option<String> {
    others.iter().find_map(|library| {
        if library.path == path {
            Some(format!(
                "The library “{}” already has this path.",
                library.name
            ))
        } else if is_inside(path, &library.path) {
            Some(format!(
                "This is inside the library “{}” ({}). Libraries can't overlap.",
                library.name, library.path
            ))
        } else if is_inside(&library.path, path) {
            Some(format!(
                "The library “{}” ({}) is inside this directory. Libraries can't overlap.",
                library.name, library.path
            ))
        } else {
            None
        }
    })
}

/// [`path_conflict`], with symbolic links resolved, against the libraries
/// whose directories can be resolved now. One whose share isn't mounted can't
/// be, and is skipped: it's checked again when it's enabled or moved.
///
/// Only checked when the directory is, since it reads every library's path,
/// and the check against concurrent saves (see [`check_conflicts`]) is only
/// by text. Both are about the overlap the walk could see, which never
/// follows a link below a library's directory: only the directory itself can
/// be one.
async fn resolved_conflict(
    path: &str,
    all: &[Library],
    current: Option<LibraryId>,
) -> Option<String> {
    let resolved = tokio::fs::canonicalize(path).await.ok()?;
    let resolved = resolved.to_str()?;

    for library in all.iter().filter(|library| current != Some(library.id)) {
        let Ok(other) = tokio::fs::canonicalize(&library.path).await else {
            continue;
        };
        let Some(other) = other.to_str() else {
            continue;
        };

        let overlap = if resolved == other {
            "is the same directory as"
        } else if is_inside(resolved, other) {
            "is inside"
        } else if is_inside(other, resolved) {
            "contains"
        } else {
            continue;
        };

        return Some(format!(
            "Through a symbolic link, this {overlap} the library “{}” ({}). Libraries can't overlap.",
            library.name, library.path
        ));
    }

    None
}

/// Opens the directory without listing it: enough to know it's there and
/// that we may read it.
async fn check_directory(path: &str) -> Result<(), String> {
    let metadata = tokio::fs::metadata(path).await.map_err(describe)?;
    if !metadata.is_dir() {
        return Err("This is a file, not a directory.".into());
    }

    // Dropped unread: opening it is the check.
    let _entries = tokio::fs::read_dir(path).await.map_err(describe)?;

    Ok(())
}

fn describe(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "No directory exists at this path. Is the share mounted?".into(),
        io::ErrorKind::PermissionDenied => {
            "Lūx doesn't have permission to read this directory.".into()
        }
        io::ErrorKind::NotADirectory => "Part of this path is a file, not a directory.".into(),
        _ => format!("This directory can't be opened: {error}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timestamp::Timestamp;

    fn library(name: &str, path: &str) -> Library {
        Library {
            id: LibraryId::generate(),
            name: name.into(),
            path: path.into(),
            is_enabled: true,
            last_scanned_at: None,
            created_at: Timestamp::from_millis(0),
            updated_at: Timestamp::from_millis(0),
        }
    }

    fn fields(name: &str, path: &str, is_enabled: bool) -> LibraryFields {
        LibraryFields {
            name: name.into(),
            path: path.into(),
            is_enabled,
        }
    }

    #[test]
    fn test_normalize_name() {
        assert_eq!(normalize_name("  Movies \n").unwrap(), "Movies");
        assert_eq!(normalize_name("Été 4K").unwrap(), "Été 4K");
        assert_eq!(
            normalize_name(&"é".repeat(MAX_NAME_CHARS))
                .unwrap()
                .chars()
                .count(),
            100
        );

        for bad in [
            "",
            "   ",
            "Mov\nies",
            "Tab\there",
            &"x".repeat(MAX_NAME_CHARS + 1),
        ] {
            assert!(normalize_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_normalize_path() {
        let cases = [
            ("/media/movies", "/media/movies"),
            ("  /media/movies/", "/media/movies"),
            ("/media/Films ", "/media/Films "),
            ("/media//movies///", "/media/movies"),
            ("/media/./movies", "/media/movies"),
            ("/média/Films à voir", "/média/Films à voir"),
            ("/a", "/a"),
        ];
        for (input, expected) in cases {
            assert_eq!(normalize_path(input).unwrap(), expected, "{input:?}");
        }

        let too_long = format!("/{}", "a".repeat(MAX_PATH_BYTES));
        for bad in [
            "",
            "media/movies",
            "./movies",
            "~/movies",
            "/media/../etc",
            "/",
            "//",
            "/media/mov\0ies",
            too_long.as_str(),
        ] {
            assert!(normalize_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_names_conflict_ignoring_case() {
        let others = [library("Straße", "/a"), library("Été", "/b")];
        let others: Vec<&Library> = others.iter().collect();

        assert!(name_conflict("STRASSE", &others).is_some());
        assert!(name_conflict("été", &others).is_some());
        assert!(name_conflict("Strasse 2", &others).is_none());

        let message = name_conflict("ÉTÉ", &others).unwrap();
        assert!(message.contains("“Été”"), "{message}");
    }

    #[test]
    fn test_paths_conflict_when_equal_or_nested() {
        let others = [library("Movies", "/media/movies")];
        let others: Vec<&Library> = others.iter().collect();

        for path in [
            "/media/movies",
            "/media/movies/4k",
            "/media",
            "/media/movies/a/b",
        ] {
            assert!(path_conflict(path, &others).is_some(), "{path}");
        }
        for path in [
            "/media/movies-4k",
            "/media/movie",
            "/media/tv",
            "/mediamovies",
        ] {
            assert!(path_conflict(path, &others).is_none(), "{path}");
        }
    }

    #[test]
    fn test_check_conflicts_skips_the_library_being_edited() {
        let movies = library("Movies", "/media/movies");
        let all = [movies.clone(), library("TV", "/media/tv")];

        check_conflicts(
            &fields("movies", "/media/movies/4k", true),
            &all,
            Some(movies.id),
        )
        .unwrap();

        let errors =
            check_conflicts(&fields("tv", "/media/tv", true), &all, Some(movies.id)).unwrap_err();
        assert!(errors.contains(NAME));
        assert!(errors.contains(PATH));
    }

    #[tokio::test]
    async fn test_check_normalizes_the_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();

        let checked = check(&fields(" Movies ", &format!("{path}//"), true), &[], None)
            .await
            .unwrap();

        assert_eq!(checked, fields("Movies", path, true));
    }

    #[tokio::test]
    async fn test_check_reports_every_invalid_field() {
        let errors = check(&fields("", "relative", true), &[], None)
            .await
            .unwrap_err();

        assert!(errors.contains(NAME));
        assert!(errors.contains(PATH));
    }

    #[tokio::test]
    async fn test_an_enabled_library_needs_a_readable_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("movie.mkv");
        std::fs::write(&file, b"").unwrap();
        let missing = dir.path().join("missing");

        for path in [&missing, &file, &file.join("below")] {
            let errors = check(&fields("Movies", path.to_str().unwrap(), true), &[], None)
                .await
                .unwrap_err();

            assert!(errors.contains(PATH), "{}", path.display());
        }

        // A disabled one can wait for its share.
        check(
            &fields("Movies", missing.to_str().unwrap(), false),
            &[],
            None,
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_paths_conflict_through_symbolic_links() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let disk = dir.path().join("disk");
        std::fs::create_dir_all(disk.join("movies/4k")).unwrap();
        symlink(disk.join("movies"), dir.path().join("films")).unwrap();
        symlink(disk.join("movies/4k"), dir.path().join("uhd")).unwrap();
        symlink(&disk, dir.path().join("everything")).unwrap();
        let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
        let all = [
            library("Movies", &path("disk/movies")),
            // Not mounted: can't be resolved, so it's no conflict.
            library("Offline", "/nonexistent/share"),
        ];

        for (name, expected) in [
            ("films", "is the same directory as"),
            ("uhd", "is inside"),
            ("everything", "contains"),
        ] {
            let errors = check(&fields("New", &path(name), true), &all, None)
                .await
                .unwrap_err();
            let message = errors.get(PATH).unwrap();

            assert!(message.contains(expected), "{name}: {message}");
            assert!(message.contains("“Movies”"), "{name}: {message}");
        }

        // The library itself, edited, is no conflict.
        check(&fields("Movies", &path("films"), true), &all, Some(&all[0]))
            .await
            .unwrap();

        // A disabled library's directory isn't read, so it isn't compared.
        check(&fields("New", &path("films"), false), &all, None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn test_editing_checks_the_directory_only_when_it_matters() {
        let current = library("Movies", "/nonexistent/movies");
        let all = [current.clone()];

        // Renaming while the share is down is fine.
        check(
            &fields("Films", "/nonexistent/movies", true),
            &all,
            Some(&current),
        )
        .await
        .unwrap();

        // Moving it, or enabling it, needs the directory.
        let moved = check(
            &fields("Movies", "/nonexistent/films", true),
            &all,
            Some(&current),
        )
        .await
        .unwrap_err();
        assert!(moved.contains(PATH));

        let disabled = Library {
            is_enabled: false,
            ..current
        };
        let enabled = check(
            &fields("Movies", "/nonexistent/movies", true),
            std::slice::from_ref(&disabled),
            Some(&disabled),
        )
        .await
        .unwrap_err();
        assert!(enabled.contains(PATH));
    }

    #[tokio::test]
    async fn test_editing_skips_the_library_itself_for_conflicts() {
        let current = library("Movies", "/nonexistent/movies");
        let other = library("TV", "/nonexistent/tv");
        let all = [current.clone(), other];

        check(
            &fields("MOVIES", "/nonexistent/movies", true),
            &all,
            Some(&current),
        )
        .await
        .unwrap();

        let errors = check(
            &fields("tv", "/nonexistent/tv/kids", false),
            &all,
            Some(&current),
        )
        .await
        .unwrap_err();
        assert!(errors.contains(NAME));
        assert!(errors.contains(PATH));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_an_unreadable_directory_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

        let result = check_directory(locked.to_str().unwrap()).await;
        // Root reads it anyway (CI runs as root), so the check only means
        // something when we can't.
        let readable = std::fs::read_dir(&locked).is_ok();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();

        if !readable {
            assert!(result.unwrap_err().contains("permission"));
        }
    }
}
