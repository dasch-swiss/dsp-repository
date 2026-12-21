//! Read-only IR surface.
//!
//! The server opens project read models read-only (a
//! `file:` URI with `mode=ro`) and exposes only a curated set of read
//! methods. Only `ReadModel` (serve) implements the [`ReadDb`]
//! trait — `IrDb` (a writable handle) does not (it wraps a `!Sync` connection;
//! see [`ReadDb`]). That
//! trait is the **only** surface a GET-only handler is permitted to
//! see.
//!
//! This is a *type-level* cut, not a grep gate. The mutating helpers
//! (`upsert_*`, `ensure_*`, `with_lifecycle_tx`, …) are `datei-store-build`'s
//! extension traits on `IrDb` and are deliberately *not* part of `ReadDb`. A
//! handler bound by `Db: ReadDb` cannot reach them — the compiler
//! enforces the contract.
//!
//! # Concurrency
//!
//! Axum runs on a multi-threaded Tokio runtime. A single
//! `rusqlite::Connection` is `!Sync`, so we cannot share one across
//! handler invocations. [`ReadModel`] holds a `deadpool-sqlite` pool of
//! per-project handles; each read checks out exactly one for the
//! duration of its closure.
//!
//! ## Mutex flag
//!
//! Connections open with rusqlite's default flags, which include
//! `SQLITE_OPEN_NO_MUTEX`. The pool serialises access per connection
//! (one checkout = one closure at a time), so SQLite's own
//! per-connection mutex would be redundant.
//!
//! ## WAL sidecar
//!
//! For a live WAL DB, SQLite requires the `-shm` shared-memory file to
//! be writable by every process touching the DB, *including* read-only
//! ones. The server's OS user must have write permission on the
//! directory holding the DB file. A `ro` bind-mount would break
//! the readers. A file the caller passes as [`JournalMode::Rollback`] (a
//! finished read model) is opened `immutable=1`: no lock, no sidecar
//! file, so neither applies.
//!
//! ## Async seam
//!
//! Every read is an `async` call: the pool checkout is awaited, and the
//! closure runs on Tokio's blocking pool (`deadpool`'s `interact`), so a
//! wait or a slow query never stalls a Tokio worker. Callers `.await` the
//! seam directly and move owned values into the closure.
//!
//! # Empty `output_assets` fallback
//!
//! [`ReadDb::read_output_asset`] returns `Ok(None)` when no row is
//! present yet (the CSS composition hasn't run for that view).
//! Handlers surface this as a `404 Not Found` with body `"asset not
//! generated yet"` — a benign "stylesheet simply absent" signal, not a
//! server failure: the presenter's reading page renders unstyled, and a
//! writable handle regenerates the CSS.

use std::future::Future;
use std::path::{Path, PathBuf};

use deadpool_sqlite::{Config, Hook, Pool, PoolError, QueueMode, Runtime, Timeouts};
use rusqlite::Connection;

use super::error::IrError;
use super::output::{read_output_asset_in_conn, OutputAsset};
use super::schema::ensure_schema_version;

/// Read-only surface of an IR database.
///
/// Every method takes `&self` (never `&mut self`) and returns owned
/// data. There are deliberately no `upsert_*`, `ensure_*`, `bump_*`,
/// or `regenerate_*` methods on this trait — that is the type-level
/// cut.
///
/// Implemented by [`ReadModel`] (the server's handle). `IrDb`
/// deliberately does NOT implement this trait — it wraps a `!Sync`
/// `rusqlite::Connection`, so a blanket impl would require a `Mutex`
/// that serialises reads and defeats WAL read-concurrency. A router
/// bound by `Db: ReadDb` never names `IrDb`, so the compiler refuses
/// any attempt to call a mutating method from a handler.
///
/// The shared render path takes a `&rusqlite::Connection` directly: the
/// server lends one via [`ReadDb::with_read_conn`], a writable handle forwards `IrDb::conn()`
/// through the thin `&self` render wrappers on `IrDb`.
pub trait ReadDb: Send + Sync + 'static {
    /// Read an `output_assets` row by name. `Ok(None)` if the row is
    /// missing — handlers map this to `404 Not Found`.
    fn read_output_asset(&self, name: &str) -> impl Future<Output = Result<Option<OutputAsset>, IrError>> + Send;

    /// Resolve a view's id-based URL segment to its internal slug
    /// (`views.name`). Returns `Ok(None)` when no view with that id
    /// exists in this project — the handler maps this to 404.
    fn view_slug_by_id(&self, view_id: i64) -> impl Future<Output = Result<Option<String>, IrError>> + Send;

    /// Lend a read-only `&Connection` to `f` for one operation. This
    /// is the seam the shared render path uses on the server side:
    /// `db.with_read_conn(move |c| viewer::render_html_for_chunk(c, …)).await`.
    ///
    /// Generic over the return type `R`. `ReadDb` is never used as a
    /// trait object (`dyn ReadDb`) anywhere in the crate — it is only
    /// ever a generic bound (`Db: ReadDb`) — so a generic method here
    /// does not break object-safety.
    ///
    /// The `ReadModel` impl awaits a pooled connection and runs `f` on
    /// Tokio's blocking pool, so `f` is `Send + 'static` and must own
    /// everything it captures. A panic in `f` is returned as
    /// [`IrError::ReadPanicked`], which the caller answers like any other error.
    fn with_read_conn<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<R, IrError> + Send + 'static,
    ) -> impl Future<Output = Result<R, IrError>> + Send
    where
        Self: Sized;
}

/// Read-only handle to an IR database, opened through a `file:` URI with
/// `mode=ro`.
///
/// Backed by a `deadpool-sqlite` connection pool: each checkout is
/// exclusive to its caller for the duration of the read. On a live WAL DB,
/// SQLite's WAL mode is read-concurrent — multiple readers plus one
/// writer (a writable handle) coexist without blocking each other. An
/// immutable snapshot has no writer.
pub struct ReadModel {
    pool: Pool,
    /// The file the pool opens.
    path: PathBuf,
    immutable: bool,
    /// Test seam: the next read panics inside the pool's `interact`.
    panic_next: std::sync::atomic::AtomicBool,
    /// Declared after `pool`: fields drop in declaration order, so the pool is released before
    /// its file is deleted.
    file_guard: Option<FileGuard>,
}

/// Deletes a model's file when dropped, on a thread of its own: unlinking a file of several GB
/// must not hold the dropping thread, which may be a Tokio worker. A connection or mapping still
/// open keeps reading the unlinked file until it closes.
struct FileGuard {
    path: PathBuf,
    project_id: String,
}

impl Drop for FileGuard {
    fn drop(&mut self) {
        let (path, project_id) = (std::mem::take(&mut self.path), std::mem::take(&mut self.project_id));
        let (on_thread, id_on_thread) = (path.clone(), project_id.clone());
        let spawned = std::thread::Builder::new()
            .name("datei-model-delete".into())
            .spawn(move || delete_model_file(&on_thread, &id_on_thread));
        if spawned.is_err() {
            delete_model_file(&path, &project_id);
        }
    }
}

/// Deletes `path`; one already gone is done, any other failure is logged.
fn delete_model_file(path: &Path, project_id: &str) {
    match std::fs::remove_file(path) {
        Ok(()) => tracing::info!(project_id, file = %path.display(), "a read model's file is deleted"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(
            project_id,
            file = %path.display(),
            error = %e,
            "a read model's file could not be deleted"
        ),
    }
}

/// The journal kind of the database file a [`ReadModel`] opens, as its
/// caller knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalMode {
    /// A rollback-journal file, as a `VACUUM INTO` snapshot is. Opened
    /// `immutable=1`: no lock, no sidecar file.
    Rollback,
    /// A WAL file, as a live IR DB is. Opened as a regular read-only
    /// database.
    Wal,
}

/// `path` as the path part of a SQLite URI: `/` stays literal, anything
/// but unreserved ASCII is percent-encoded.
fn percent_encode_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Bytes of the database file each pooled connection reads through a
/// memory map: the bundled SQLite's ceiling (`SQLITE_MAX_MMAP_SIZE`). The
/// mapped pages are one copy per file in the operating system's page
/// cache, shared by every connection and every project's pool, and the
/// system reclaims them under memory pressure.
#[doc(hidden)]
pub const READ_MMAP_BYTES: i64 = 2_147_418_112;

/// Per-connection page cache in KiB (`cache_size = -8000` is 8 000 KiB).
/// Each connection holds its own cache; it serves the pages beyond
/// [`READ_MMAP_BYTES`].
#[doc(hidden)]
pub const READ_CACHE_KIB: i64 = 8_000;

/// How long a read waits for a free pooled connection.
const CHECKOUT_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

fn pool_error(e: PoolError) -> IrError {
    IrError::Pool(format!("checkout: {e}"))
}

impl ReadModel {
    /// Open a read-only pooled handle to the IR DB at `path`.
    ///
    /// The pool size scales with the host CPU count (clamped to
    /// 4..=8). A writable handle owns the writer; serve only needs
    /// to fan out concurrent reads, so a modest pool is enough.
    ///
    /// The pool opens connections lazily, so `open` checks one out and
    /// reads `PRAGMA user_version` (the file header): a missing or
    /// non-database file fails here.
    ///
    /// Every pooled connection keeps its temporary storage in memory
    /// (`temp_store = MEMORY`): a file-backed temp store fails in the
    /// container's tmpfs.
    ///
    /// Every pooled connection maps [`READ_MMAP_BYTES`] of the file and sets
    /// a page cache of [`READ_CACHE_KIB`] KiB.
    ///
    /// Connections open through a `file:` URI with `mode=ro`. The caller
    /// passes the file's [`JournalMode`]. [`JournalMode::Rollback`] (a
    /// `VACUUM INTO` snapshot of a WAL database, which is what a published
    /// bundle is) adds `immutable=1`: the file is read as it was when the
    /// pool was opened, with no lock or sidecar file. deadpool
    /// keeps idle connections without expiry; a connection is replaced only
    /// when its recycle check fails (a panic poisoned it), and the
    /// replacement reopens the same path. [`JournalMode::Wal`] (a live IR
    /// DB) is opened as a regular read-only database. See
    /// `docs/src/datei/search-index.md` ("Presenter search").
    pub async fn open(path: &Path, journal: JournalMode) -> Result<Self, IrError> {
        let abs = std::path::absolute(path).map_err(|e| IrError::Pool(format!("resolve {}: {e}", path.display())))?;
        let immutable = journal == JournalMode::Rollback;
        let uri = format!(
            "file:{}?mode=ro{}",
            percent_encode_path(&abs),
            if immutable { "&immutable=1" } else { "" }
        );
        let pool_size = (num_cpus::get() * 2).clamp(4, 8);
        let Ok(builder) = Config::new(uri).builder(Runtime::Tokio1);
        let pool = builder
            .max_size(pool_size)
            // The most recently used connection holds the warm page cache.
            .queue_mode(QueueMode::Lifo)
            .timeouts(Timeouts { wait: Some(CHECKOUT_WAIT), create: None, recycle: None })
            .post_create(Hook::async_fn(|conn, _| {
                Box::pin(async move {
                    conn.interact(|c| {
                        c.execute_batch(&format!(
                            "PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; \
                             PRAGMA cache_size = -{READ_CACHE_KIB}; PRAGMA mmap_size = {READ_MMAP_BYTES};"
                        ))
                    })
                    .await
                    .map_err(|e| deadpool_sqlite::HookError::Message(format!("init: {e}").into()))?
                    .map_err(deadpool_sqlite::HookError::Backend)
                })
            }))
            .build()
            .map_err(|e| IrError::Pool(format!("pool build: {e}")))?;
        let db = Self {
            pool,
            path: abs.clone(),
            immutable,
            panic_next: std::sync::atomic::AtomicBool::new(false),
            file_guard: None,
        };
        let found = db
            .with_conn(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)))
            .await?
            .map_err(IrError::from)?;
        ensure_schema_version(path, found)?;
        Ok(db)
    }

    /// Run `f` on a pooled connection checked out within `timeout`; `None`
    /// when every connection stayed checked out. A pool that has no
    /// connection and cannot open one is an [`IrError::Pool`]. `timeout`
    /// bounds only the pool checkout; the caller bounds the query itself
    /// (search's progress-handler deadline).
    pub async fn with_conn_within<R: Send + 'static>(
        &self,
        timeout: std::time::Duration,
        f: impl FnOnce(&Connection) -> R + Send + 'static,
    ) -> Result<Option<R>, IrError> {
        let timeouts = Timeouts { wait: Some(timeout), create: None, recycle: None };
        match self.pool.timeout_get(&timeouts).await {
            Ok(conn) => self.run(conn, f).await.map(Some),
            Err(PoolError::Timeout(_)) if self.pool.status().size > 0 => {
                tracing::warn!("no pooled connection within the search budget");
                Ok(None)
            }
            Err(e) => Err(pool_error(e)),
        }
    }

    /// Deletes the file this handle opened once the handle is dropped, after its pool, on a thread
    /// of its own. The deletion is logged with `project_id`. For a model no other handle will open
    /// again.
    pub fn delete_file_when_dropped(&mut self, project_id: &str) {
        self.file_guard = Some(FileGuard { path: self.path.clone(), project_id: project_id.to_owned() });
    }

    /// Whether the file was opened `immutable=1`.
    #[doc(hidden)]
    pub fn is_immutable(&self) -> bool {
        self.immutable
    }

    /// Test seam: the next read through this handle panics inside the pool's `interact`, as a
    /// read with a bug would.
    #[doc(hidden)]
    pub fn panic_on_next_read(&self) {
        self.panic_next.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Run `f` on `conn` via the blocking pool.
    async fn run<R: Send + 'static>(
        &self,
        conn: deadpool_sqlite::Connection,
        f: impl FnOnce(&Connection) -> R + Send + 'static,
    ) -> Result<R, IrError> {
        // A plain load first keeps the shared cache line read-only on every production read.
        let panic = self.panic_next.load(std::sync::atomic::Ordering::Relaxed)
            && self.panic_next.swap(false, std::sync::atomic::Ordering::SeqCst);
        // A panic inside `f` becomes an error like any other, so the caller
        // answers it (a 500 for a request) instead of unwinding.
        conn.interact(move |c| {
            assert!(!panic, "a read panics, as the test asked");
            f(c)
        })
        .await
        .map_err(|e| match e {
            deadpool_sqlite::InteractError::Panic(payload) => IrError::ReadPanicked(panic_message(&*payload)),
            deadpool_sqlite::InteractError::Cancelled => IrError::ReadCancelled,
        })
    }

    /// Borrow a pooled read-only connection for one operation.
    async fn with_conn<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> R + Send + 'static,
    ) -> Result<R, IrError> {
        let conn = self.pool.get().await.map_err(pool_error)?;
        self.run(conn, f).await
    }

    /// Test-only escape hatch: hand a raw `&Connection` to a
    /// caller, for tests that confirm the
    /// pool rejects writes at the SQLite layer (the production
    /// surface, [`ReadDb`], has no execute-arbitrary-SQL method, so
    /// the negative test needs this back door).
    #[doc(hidden)]
    pub async fn with_conn_for_test<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<R, IrError> + Send + 'static,
    ) -> Result<R, IrError> {
        self.with_conn(f).await?
    }
}

impl ReadDb for ReadModel {
    async fn read_output_asset(&self, name: &str) -> Result<Option<OutputAsset>, IrError> {
        let name = name.to_owned();
        self.with_conn(move |c| read_output_asset_in_conn(c, &name)).await?
    }

    async fn view_slug_by_id(&self, view_id: i64) -> Result<Option<String>, IrError> {
        use rusqlite::OptionalExtension;
        self.with_conn(move |c| {
            let row: Option<String> = c
                .query_row("SELECT name FROM views WHERE id = ?1", rusqlite::params![view_id], |r| r.get(0))
                .optional()?;
            Ok(row)
        })
        .await?
    }

    async fn with_read_conn<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<R, IrError> + Send + 'static,
    ) -> Result<R, IrError> {
        self.with_conn(f).await?
    }
}

/// A panic payload as text for the log: a `String` or `&str` payload, else a placeholder.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_else(|| "a panic with a payload that is not text".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::IrDb;

    async fn finished_model(dir: &tempfile::TempDir) -> ReadModel {
        let path = dir.path().join("model.sqlite");
        IrDb::open(&path).unwrap().finish().unwrap();
        ReadModel::open(&path, JournalMode::Rollback).await.unwrap()
    }

    #[test]
    fn a_finished_model_leaves_no_log_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.sqlite");
        IrDb::open(&path).unwrap().finish().unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["model.sqlite"]);
    }

    #[tokio::test]
    async fn a_read_that_panics_is_an_error_naming_the_panic() {
        let dir = tempfile::tempdir().unwrap();
        let model = finished_model(&dir).await;
        let result: Result<(), IrError> = model.with_read_conn(|_| panic!("boom")).await;
        assert!(matches!(result, Err(IrError::ReadPanicked(m)) if m == "boom"));
        // The pool still serves reads after the panic.
        let one: i64 = model
            .with_read_conn(|c| Ok(c.query_row("SELECT 1", [], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(one, 1);
    }

    #[tokio::test]
    async fn a_reader_cannot_write() {
        let dir = tempfile::tempdir().unwrap();
        let model = finished_model(&dir).await;
        let result = model.with_read_conn(|c| Ok(c.execute("CREATE TEMP TABLE t (x)", [])?)).await;
        assert!(matches!(result, Err(IrError::Sqlite(_))), "{result:?}");
    }

    /// Catches a model's file deleted under a reader that still holds a clone, and an old model
    /// left on disk once its last holder is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn test_a_guarded_model_reads_through_a_clone_and_its_file_goes_with_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.sqlite");
        let mut model = finished_model(&dir).await;
        model.delete_file_when_dropped("0001");
        let model = std::sync::Arc::new(model);
        let clone = model.clone();

        drop(model);
        let one: i64 = clone
            .with_read_conn(|c| Ok(c.query_row("SELECT 1", [], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(one, 1);
        assert!(path.exists(), "the file stays while a clone holds the model");

        drop(clone);
        for _ in 0..500 {
            if !path.exists() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the file is not deleted after the last clone dropped");
    }

    #[tokio::test]
    async fn a_missing_model_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let result = ReadModel::open(&dir.path().join("absent.sqlite"), JournalMode::Rollback).await;
        assert!(result.is_err());
    }
}
