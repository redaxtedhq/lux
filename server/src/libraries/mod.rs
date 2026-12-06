//! Libraries: the directories the user wants scanned.
//!
//! [`add`] and [`edit`] are what the API calls: they check the user's fields
//! (see [`validate`]) and save them, atomically with the checks against the
//! other libraries. The rest are plain functions over the table, which trust
//! their input: the database itself enforces only unique paths, and names
//! unique ignoring ASCII case.

mod validate;

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use crate::ids::LibraryId;
use crate::timestamp::Timestamp;
use crate::validation::FieldErrors;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub path: String,
    pub is_enabled: bool,
    /// When a scan of this library last completed.
    pub last_scanned_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// What the user chooses about a library, when adding or editing one. Also
/// the API's request body for both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryFields {
    pub name: String,
    pub path: String,
    pub is_enabled: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("no library has this id")]
    NotFound,

    #[error("some fields are invalid")]
    Invalid(FieldErrors),

    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Checks the user's fields and, if they're valid, saves them as a new
/// library. The name and path are saved normalized.
pub async fn add(
    pool: &SqlitePool,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Library, SaveError> {
    // The full check reads the filesystem, which on a NAS can stall, so it
    // runs before the write lock is taken; only the conflict check repeats
    // under it.
    let fields = validate::check(fields, &list(pool).await?, None)
        .await
        .map_err(SaveError::Invalid)?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    validate::check_conflicts(&fields, &list(&mut *tx).await?, None).map_err(SaveError::Invalid)?;
    let library = insert_with(&mut tx, &fields, now).await?;
    tx.commit().await?;

    Ok(library)
}

/// Like [`add`], but replaces the fields of library `id`.
pub async fn edit(
    pool: &SqlitePool,
    id: LibraryId,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Library, SaveError> {
    let all = list(pool).await?;
    let current = all
        .iter()
        .find(|library| library.id == id)
        .ok_or(SaveError::NotFound)?;
    let fields = validate::check(fields, &all, Some(current))
        .await
        .map_err(SaveError::Invalid)?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    validate::check_conflicts(&fields, &list(&mut *tx).await?, Some(id))
        .map_err(SaveError::Invalid)?;
    let library = update_with(&mut tx, id, &fields, now)
        .await?
        .ok_or(SaveError::NotFound)?;
    tx.commit().await?;

    Ok(library)
}

/// Ordered by name, ignoring ASCII case.
pub async fn list<'c, E>(executor: E) -> Result<Vec<Library>, sqlx::Error>
where
    E: sqlx::Executor<'c, Database = sqlx::Sqlite>,
{
    sqlx::query_as(
        "SELECT id, name, path, is_enabled, last_scanned_at, created_at, updated_at \
         FROM libraries ORDER BY name",
    )
    .fetch_all(executor)
    .await
}

pub async fn find(pool: &SqlitePool, id: LibraryId) -> Result<Option<Library>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, name, path, is_enabled, last_scanned_at, created_at, updated_at \
         FROM libraries WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Fails with a unique-constraint violation if the name (ignoring ASCII case)
/// or the path is taken.
pub async fn insert(
    pool: &SqlitePool,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Library, sqlx::Error> {
    insert_with(&mut *pool.acquire().await?, fields, now).await
}

async fn insert_with(
    conn: &mut SqliteConnection,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Library, sqlx::Error> {
    sqlx::query_as(
        "INSERT INTO libraries (id, name, path, is_enabled, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
         RETURNING id, name, path, is_enabled, last_scanned_at, created_at, updated_at",
    )
    .bind(LibraryId::generate())
    .bind(&fields.name)
    .bind(&fields.path)
    .bind(fields.is_enabled)
    .bind(now)
    .fetch_one(conn)
    .await
}

/// `None` if there's no such library. Fails like [`insert`] on a taken name or
/// path.
///
/// What a new path does to the library's files depends on how it relates to
/// the old one:
///
/// - Elsewhere entirely (a share mounted somewhere new): the files move with
///   the library, each keeping its path relative to it. If they're the same
///   files, the next scan finds them unchanged and doesn't probe them again;
///   if not, it probes or sweeps them like any other change.
/// - Inside the old path (the library narrowed): files under the new path are
///   still where they were; the rest are no longer in the library, and are
///   deleted.
/// - Around the old path (the library widened): every file is still where it
///   was, and in the library.
pub async fn update(
    pool: &SqlitePool,
    id: LibraryId,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Option<Library>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let library = update_with(&mut tx, id, fields, now).await?;
    tx.commit().await?;

    Ok(library)
}

/// [`update`], in a transaction the caller commits.
async fn update_with(
    conn: &mut SqliteConnection,
    id: LibraryId,
    fields: &LibraryFields,
    now: Timestamp,
) -> Result<Option<Library>, sqlx::Error> {
    let old_path: Option<String> = sqlx::query_scalar("SELECT path FROM libraries WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    let Some(old_path) = old_path else {
        return Ok(None);
    };

    let library = sqlx::query_as(
        "UPDATE libraries SET name = ?1, path = ?2, is_enabled = ?3, updated_at = ?4 \
         WHERE id = ?5 \
         RETURNING id, name, path, is_enabled, last_scanned_at, created_at, updated_at",
    )
    .bind(&fields.name)
    .bind(&fields.path)
    .bind(fields.is_enabled)
    .bind(now)
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;

    let new_path = fields.path.as_str();
    if is_inside(new_path, &old_path) {
        // `substr` rather than LIKE, whose wildcards a path may contain.
        sqlx::query(
            "DELETE FROM media_files \
             WHERE library_id = ?1 AND substr(path, 1, length(?2) + 1) != ?2 || '/'",
        )
        .bind(id)
        .bind(new_path)
        .execute(&mut *conn)
        .await?;
    } else if new_path != old_path && !is_inside(&old_path, new_path) {
        // No file's new path can be another's old one: the two trees are
        // disjoint, and paths are unique.
        sqlx::query(
            "UPDATE media_files SET path = ?1 || substr(path, length(?2) + 1), updated_at = ?3 \
             WHERE library_id = ?4",
        )
        .bind(new_path)
        .bind(&old_path)
        .bind(now)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }

    Ok(Some(library))
}

/// Whether normalized path `path` is strictly below normalized path `dir`.
fn is_inside(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Deletes the library and, with it, its media files. `false` if there was no
/// such library.
pub async fn delete(pool: &SqlitePool, id: LibraryId) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;

    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn fields(name: &str, path: &str) -> LibraryFields {
        LibraryFields {
            name: name.into(),
            path: path.into(),
            is_enabled: true,
        }
    }

    fn is_unique_violation(error: &sqlx::Error) -> bool {
        error
            .as_database_error()
            .is_some_and(|error| error.is_unique_violation())
    }

    #[tokio::test]
    async fn test_insert_find_and_list() {
        let pool = db::open_in_memory().await.unwrap();
        let now = Timestamp::from_millis(1_000);

        let movies = insert(&pool, &fields("Movies", "/media/movies"), now)
            .await
            .unwrap();
        let anime = insert(&pool, &fields("anime", "/media/anime"), now)
            .await
            .unwrap();

        assert_eq!(movies.name, "Movies");
        assert!(movies.is_enabled);
        assert_eq!(movies.last_scanned_at, None);
        assert_eq!((movies.created_at, movies.updated_at), (now, now));

        assert_eq!(find(&pool, movies.id).await.unwrap(), Some(movies.clone()));
        assert_eq!(find(&pool, LibraryId::generate()).await.unwrap(), None);

        // Ordered by name, ignoring ASCII case.
        assert_eq!(list(&pool).await.unwrap(), [anime, movies]);
    }

    #[tokio::test]
    async fn test_names_and_paths_are_unique() {
        let pool = db::open_in_memory().await.unwrap();
        let now = Timestamp::from_millis(1_000);
        insert(&pool, &fields("Movies", "/media/movies"), now)
            .await
            .unwrap();

        let same_name = insert(&pool, &fields("MOVIES", "/media/films"), now)
            .await
            .unwrap_err();
        let same_path = insert(&pool, &fields("Films", "/media/movies"), now)
            .await
            .unwrap_err();

        assert!(is_unique_violation(&same_name), "{same_name}");
        assert!(is_unique_violation(&same_path), "{same_path}");
    }

    #[tokio::test]
    async fn test_update() {
        let pool = db::open_in_memory().await.unwrap();
        let created = insert(
            &pool,
            &fields("Movies", "/media/movies"),
            Timestamp::from_millis(1_000),
        )
        .await
        .unwrap();

        let later = Timestamp::from_millis(2_000);
        let changes = LibraryFields {
            name: "Films".into(),
            path: "/media/films".into(),
            is_enabled: false,
        };
        let updated = update(&pool, created.id, &changes, later)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(updated.name, "Films");
        assert_eq!(updated.path, "/media/films");
        assert!(!updated.is_enabled);
        assert_eq!(updated.created_at, created.created_at);
        assert_eq!(updated.updated_at, later);

        let missing = update(&pool, LibraryId::generate(), &changes, later)
            .await
            .unwrap();
        assert_eq!(missing, None);
    }

    #[tokio::test]
    async fn test_delete() {
        let pool = db::open_in_memory().await.unwrap();
        let library = insert(
            &pool,
            &fields("Movies", "/media/movies"),
            Timestamp::from_millis(1_000),
        )
        .await
        .unwrap();

        assert!(delete(&pool, library.id).await.unwrap());
        assert!(!delete(&pool, library.id).await.unwrap());
        assert_eq!(find(&pool, library.id).await.unwrap(), None);
    }
}
