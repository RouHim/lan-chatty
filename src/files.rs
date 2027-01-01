//! Shared-folder storage with root confinement and atomic uploads.

use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum FileError {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
    InsufficientStorage(String),
    RangeNotSatisfiable(String, u64),
    Internal(String),
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileError::BadRequest(message)
            | FileError::NotFound(message)
            | FileError::Conflict(message)
            | FileError::InsufficientStorage(message)
            | FileError::Internal(message) => f.write_str(message),
            FileError::RangeNotSatisfiable(message, _) => f.write_str(message),
        }
    }
}

impl std::error::Error for FileError {}

#[derive(Debug, serde::Serialize)]
pub struct FileInfo {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, serde::Serialize)]
pub struct DirInfo {
    pub name: String,
    pub path: String,
}

#[derive(Debug, serde::Serialize)]
pub struct FolderListing {
    pub path: String,
    pub dirs: Vec<DirInfo>,
    pub files: Vec<FileInfo>,
}

pub struct Download {
    pub reader: std::io::Take<std::fs::File>,
    pub info: FileInfo,
    pub start: u64,
    pub length: u64,
    pub partial: bool,
}

const MIN_FREE_BYTES: u64 = 1024 * 1024 * 1024;
const TEMP_DIR_NAME: &str = ".lan-chatty-uploads";

pub(crate) fn check_space(available: u64, incoming: u64, what: &str) -> Result<(), FileError> {
    let usable = available.checked_sub(MIN_FREE_BYTES).ok_or_else(|| {
        FileError::InsufficientStorage("less than 1 GiB of free space remains".to_string())
    })?;
    if incoming > usable {
        return Err(FileError::InsufficientStorage(format!(
            "{what} needs {incoming} bytes but only {usable} bytes are available below the 1 GiB reserve"
        )));
    }
    Ok(())
}

pub(crate) fn ensure_space(dir: &Path, incoming: u64, what: &str) -> Result<(), FileError> {
    let available =
        fs4::available_space(dir).map_err(|e| io_error("cannot check free space", dir, e))?;
    check_space(available, incoming, what)
}

pub struct FileStore {
    root: PathBuf,
    temp_dir: PathBuf,
}

impl FileStore {
    pub fn open(root: &Path) -> Result<FileStore, FileError> {
        // Normalize trailing separators and `.` before lstat so a final symlink is not followed.
        let metadata_path = root.components().collect::<PathBuf>();
        let metadata = std::fs::symlink_metadata(&metadata_path).map_err(|e| {
            FileError::Internal(format!("cannot access files root {}: {e}", root.display()))
        })?;
        if metadata.file_type().is_symlink() {
            return Err(FileError::Internal(format!(
                "files root {} must not be a symlink",
                root.display()
            )));
        }
        if !metadata.is_dir() {
            return Err(FileError::Internal(format!(
                "files root {} is not a directory",
                root.display()
            )));
        }
        let root = root.canonicalize().map_err(|e| {
            FileError::Internal(format!(
                "cannot canonicalize files root {}: {e}",
                root.display()
            ))
        })?;
        std::fs::read_dir(&root).map_err(|e| io_error("cannot read files root", &root, e))?;

        let temp_dir = root.join(TEMP_DIR_NAME);
        match std::fs::symlink_metadata(&temp_dir) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(FileError::Internal(format!(
                        "temp path {} must be a real directory",
                        temp_dir.display()
                    )));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&temp_dir)
                    .map_err(|e| io_error("cannot create temp directory", &temp_dir, e))?;
            }
            Err(e) => return Err(io_error("cannot inspect temp directory", &temp_dir, e)),
        }
        for entry in std::fs::read_dir(&temp_dir)
            .map_err(|e| io_error("cannot read temp directory", &temp_dir, e))?
        {
            let entry = entry.map_err(|e| io_error("cannot read temp entry", &temp_dir, e))?;
            let file_type = entry
                .file_type()
                .map_err(|e| io_error("cannot inspect temp entry", &entry.path(), e))?;
            if file_type.is_symlink() {
                return Err(FileError::Internal(format!(
                    "temp entry {} must not be a symlink",
                    entry.path().display()
                )));
            }
            if file_type.is_file() {
                std::fs::remove_file(entry.path())
                    .map_err(|e| io_error("cannot remove stale temp file", &entry.path(), e))?;
            }
        }
        for directory in [&root, &temp_dir] {
            drop(
                tempfile::NamedTempFile::new_in(directory)
                    .map_err(|e| io_error("files directory is not writable", directory, e))?,
            );
        }
        Ok(FileStore { root, temp_dir })
    }

    pub fn list(&self, path: &str) -> Result<FolderListing, FileError> {
        let directory = self.directory(path)?;
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&directory)
            .map_err(|e| io_error("cannot list directory", &directory, e))?
        {
            let entry =
                entry.map_err(|e| io_error("cannot read directory entry", &directory, e))?;
            let name = match entry.file_name().into_string() {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(path = %entry.path().display(), "skipping non-UTF-8 file name");
                    continue;
                }
            };
            if name.starts_with('.') {
                continue;
            }
            let metadata = std::fs::symlink_metadata(entry.path())
                .map_err(|e| io_error("cannot inspect directory entry", &entry.path(), e))?;
            if metadata.file_type().is_symlink() {
                continue;
            }
            let child_path = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            if metadata.is_dir() {
                dirs.push(DirInfo {
                    name,
                    path: child_path,
                });
            } else if metadata.is_file() {
                files.push(FileInfo {
                    name,
                    path: child_path,
                    size: metadata.len(),
                });
            }
        }
        dirs.sort_by(|a, b| a.name.cmp(&b.name));
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(FolderListing {
            path: path.to_string(),
            dirs,
            files,
        })
    }

    pub fn write_upload(
        &self,
        name: &str,
        reader: &mut dyn Read,
        content_length: u64,
    ) -> Result<FileInfo, FileError> {
        validate_component(name)?;
        ensure_space(&self.temp_dir, content_length, "upload")?;
        let target = self.root.join(name);
        let mut temp = tempfile::NamedTempFile::new_in(&self.temp_dir)
            .map_err(|e| io_error("cannot create upload temp file", &self.temp_dir, e))?;
        let mut limited = reader.take(content_length);
        let mut buffer = [0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let count = limited
                .read(&mut buffer)
                .map_err(|e| FileError::BadRequest(format!("cannot read upload {name:?}: {e}")))?;
            if count == 0 {
                break;
            }
            std::io::Write::write_all(&mut temp, &buffer[..count])
                .map_err(|e| io_error("cannot write upload", &target, e))?;
            written += count as u64;
            // shortcut: concurrent writers can race the reserve check; serialize uploads when a hard guarantee is needed.
            ensure_space(&self.temp_dir, 0, "upload")?;
        }
        if written != content_length {
            return Err(FileError::BadRequest(format!(
                "upload {name:?} ended after {written} of {content_length} bytes"
            )));
        }
        // every LAN user may read and edit shared uploads; set before the rename so the final path never exists with another mode
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o777))
                .map_err(|e| io_error("cannot set upload permissions", &target, e))?;
        }
        persist_no_clobber(temp, &target)?;
        Ok(FileInfo {
            name: name.to_string(),
            path: name.to_string(),
            size: written,
        })
    }

    pub fn open_download(&self, path: &str, range: Option<&str>) -> Result<Download, FileError> {
        validate_relative(path, false)?;
        let (parent, name) = path
            .rsplit_once('/')
            .map_or(("", path), |(parent, name)| (parent, name));
        let directory = self.directory(parent)?;
        let full_path = directory.join(name);
        let metadata = std::fs::symlink_metadata(&full_path)
            .map_err(|_| FileError::NotFound(format!("file not found: {path}")))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(FileError::NotFound(format!("file not found: {path}")));
        }
        // shortcut: hostile host-side file swaps can race these checks; use openat2 resolution flags if that threat matters.
        let canonical = full_path
            .canonicalize()
            .map_err(|e| io_error("cannot canonicalize download", &full_path, e))?;
        if !canonical.starts_with(&self.root) {
            return Err(FileError::BadRequest("path escapes files root".to_string()));
        }
        let mut file = std::fs::File::open(&canonical)
            .map_err(|e| io_error("cannot open download", &canonical, e))?;
        let total_size = file
            .metadata()
            .map_err(|e| io_error("cannot inspect download", &canonical, e))?
            .len();
        let (start, length, partial) = Self::parse_range(range, total_size)?;
        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(start))
            .map_err(|e| io_error("cannot seek download", &canonical, e))?;
        Ok(Download {
            reader: file.take(length),
            info: FileInfo {
                name: name.to_string(),
                path: path.to_string(),
                size: total_size,
            },
            start,
            length,
            partial,
        })
    }

    fn parse_range(range: Option<&str>, total_size: u64) -> Result<(u64, u64, bool), FileError> {
        let Some(header) = range else {
            return Ok((0, total_size, false));
        };
        let value = header
            .trim()
            .strip_prefix("bytes=")
            .ok_or_else(|| FileError::BadRequest(format!("invalid Range header: {header:?}")))?;
        if value.contains(',') {
            return Err(FileError::BadRequest(
                "multiple ranges are not supported".to_string(),
            ));
        }
        let (start, end) = value
            .split_once('-')
            .ok_or_else(|| FileError::BadRequest(format!("invalid Range header: {header:?}")))?;
        if start.is_empty() {
            let suffix = end
                .parse::<u64>()
                .map_err(|_| FileError::BadRequest(format!("invalid Range header: {header:?}")))?;
            if suffix == 0 || total_size == 0 {
                return Err(FileError::RangeNotSatisfiable(
                    "empty suffix range".to_string(),
                    total_size,
                ));
            }
            let length = suffix.min(total_size);
            return Ok((total_size - length, length, true));
        }
        let start = start
            .parse::<u64>()
            .map_err(|_| FileError::BadRequest(format!("invalid Range header: {header:?}")))?;
        if start >= total_size {
            return Err(FileError::RangeNotSatisfiable(
                format!("range starts at {start}, file has {total_size} bytes"),
                total_size,
            ));
        }
        let length = if end.is_empty() {
            total_size - start
        } else {
            let end = end
                .parse::<u64>()
                .map_err(|_| FileError::BadRequest(format!("invalid Range header: {header:?}")))?;
            if end < start {
                return Err(FileError::BadRequest(format!(
                    "invalid Range header: {header:?}"
                )));
            }
            end.min(total_size - 1) - start + 1
        };
        Ok((start, length, true))
    }

    fn directory(&self, path: &str) -> Result<PathBuf, FileError> {
        validate_relative(path, true)?;
        let mut current = self.root.clone();
        for component in path.split('/') {
            if component.is_empty() {
                continue;
            }
            current.push(component);
            let metadata = std::fs::symlink_metadata(&current)
                .map_err(|_e| FileError::NotFound(format!("directory not found: {path}")))?;
            if metadata.file_type().is_symlink() {
                return Err(FileError::NotFound(format!("directory not found: {path}")));
            }
            if !metadata.is_dir() {
                return Err(FileError::BadRequest(format!("not a directory: {path}")));
            }
        }
        // shortcut: hostile host-side directory swaps can race these checks; use openat2 resolution flags if that threat matters.
        let canonical = current
            .canonicalize()
            .map_err(|e| io_error("cannot canonicalize directory", &current, e))?;
        if !canonical.starts_with(&self.root) {
            return Err(FileError::BadRequest("path escapes files root".to_string()));
        }
        Ok(canonical)
    }
}

fn validate_component(value: &str) -> Result<(), FileError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.starts_with('.')
        || value.contains('/')
        || value.contains('\\')
        || value.chars().any(char::is_control)
        || value.len() > 255
    {
        return Err(FileError::BadRequest(format!(
            "invalid file name or path component: {value:?}"
        )));
    }
    Ok(())
}

fn validate_relative(path: &str, allow_empty: bool) -> Result<(), FileError> {
    if path.is_empty() {
        return if allow_empty {
            Ok(())
        } else {
            Err(FileError::BadRequest("path must not be empty".to_string()))
        };
    }
    if path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || Path::new(path).is_absolute()
    {
        return Err(FileError::BadRequest(format!(
            "invalid relative path: {path:?}"
        )));
    }
    for component in path.split('/') {
        validate_component(component)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn persist_no_clobber(temp: tempfile::NamedTempFile, target: &Path) -> Result<(), FileError> {
    let (_file, mut temp_path) = temp.into_parts();
    let source: &Path = temp_path.as_ref();
    match rustix::fs::renameat_with(
        rustix::fs::CWD,
        source,
        rustix::fs::CWD,
        target,
        rustix::fs::RenameFlags::NOREPLACE,
    ) {
        Ok(()) => {
            temp_path.disable_cleanup(true);
            Ok(())
        }
        Err(e) if e == rustix::io::Errno::EXIST => Err(FileError::Conflict(format!(
            "file already exists: {}",
            target.display()
        ))),
        Err(e) => Err(FileError::Internal(format!(
            "cannot persist upload {}: {e}",
            target.display()
        ))),
    }
}

#[cfg(not(target_os = "linux"))]
fn persist_no_clobber(temp: tempfile::NamedTempFile, target: &Path) -> Result<(), FileError> {
    match temp.persist_noclobber(target) {
        Ok(_file) => Ok(()),
        Err(e) => {
            let kind = e.error.kind();
            let message = e.error.to_string();
            if kind == std::io::ErrorKind::AlreadyExists {
                Err(FileError::Conflict(format!(
                    "file already exists: {}",
                    target.display()
                )))
            } else {
                Err(FileError::Internal(format!(
                    "cannot persist upload {}: {message}",
                    target.display()
                )))
            }
        }
    }
}

fn io_error(action: &str, path: &Path, error: std::io::Error) -> FileError {
    FileError::Internal(format!("{action} {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn given_free_space_reserve_when_checking_then_only_space_above_cap_is_usable() {
        assert!(check_space(MIN_FREE_BYTES + 100, 100, "upload").is_ok());
        let over = check_space(MIN_FREE_BYTES + 100, 101, "upload").unwrap_err();
        assert!(
            over.to_string().contains(
                "upload needs 101 bytes but only 100 bytes are available below the 1 GiB reserve"
            ),
            "got: {over}"
        );
        let under = check_space(MIN_FREE_BYTES - 1, 1, "upload").unwrap_err();
        assert!(
            under.to_string().contains("less than 1 GiB"),
            "got: {under}"
        );
    }

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> TestDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "lan-chatty-files-{}-{nanos}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{e}"));
            TestDir(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn store(dir: &TestDir) -> FileStore {
        FileStore::open(dir.path()).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn given_existing_directory_when_opening_file_store_then_it_opens() {
        let dir = TestDir::new();
        assert!(FileStore::open(dir.path()).is_ok());
    }

    #[test]
    fn given_missing_directory_when_opening_file_store_then_it_fails() {
        let dir = TestDir::new();
        assert!(FileStore::open(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn given_regular_file_when_opening_file_store_then_it_fails() {
        let dir = TestDir::new();
        let file = dir.path().join("root-file");
        std::fs::write(&file, b"not a directory").unwrap_or_else(|e| panic!("{e}"));
        assert!(FileStore::open(&file).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn given_symlink_when_opening_file_store_then_it_fails() {
        let dir = TestDir::new();
        let link = dir.path().join("root-link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap_or_else(|e| panic!("{e}"));
        assert!(FileStore::open(&link).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn given_symlink_with_trailing_path_syntax_when_opening_file_store_then_it_fails() {
        let dir = TestDir::new();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap_or_else(|e| panic!("{e}"));
        let link = dir.path().join("root-link");
        std::os::unix::fs::symlink(&target, &link).unwrap_or_else(|e| panic!("{e}"));
        for suffix in ["/", "/."] {
            let mut path = link.as_os_str().to_os_string();
            path.push(suffix);
            assert!(FileStore::open(Path::new(&path)).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn given_read_only_root_with_writable_temp_dir_when_opening_file_store_then_it_fails() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TestDir::new();
        let temp = dir.path().join(TEMP_DIR_NAME);
        std::fs::create_dir(&temp).unwrap_or_else(|e| panic!("{e}"));
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o777))
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555))
            .unwrap_or_else(|e| panic!("{e}"));
        let result = FileStore::open(dir.path());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(result.is_err());
    }

    #[test]
    fn given_root_upload_when_writing_then_listing_returns_unicode_name_and_size() {
        let dir = TestDir::new();
        let store = store(&dir);
        let mut body = &b"hello files"[..];
        let uploaded = store
            .write_upload("hällo world.txt", &mut body, 11)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(uploaded.size, 11);

        let listing = store.list("").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listing.files.len(), 1);
        assert_eq!(listing.files[0].name, "hällo world.txt");
        assert_eq!(listing.files[0].path, "hällo world.txt");
        assert_eq!(listing.files[0].size, 11);
    }

    #[cfg(unix)]
    #[test]
    fn given_upload_when_writing_then_file_is_world_readable_and_writable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TestDir::new();
        let store = store(&dir);
        store
            .write_upload("shared.txt", &mut &b"data"[..], 4)
            .unwrap_or_else(|e| panic!("{e}"));
        let mode = std::fs::metadata(dir.path().join("shared.txt"))
            .unwrap_or_else(|e| panic!("{e}"))
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o777);
    }

    #[test]
    fn given_duplicate_upload_when_writing_then_original_is_preserved() {
        let dir = TestDir::new();
        let store = store(&dir);
        store
            .write_upload("same.txt", &mut &b"first"[..], 5)
            .unwrap_or_else(|e| panic!("{e}"));
        let result = store.write_upload("same.txt", &mut &b"second"[..], 6);
        assert!(matches!(result, Err(FileError::Conflict(_))));

        let listing = store.list("").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listing.files.len(), 1);
        assert_eq!(listing.files[0].size, 5);
    }

    #[test]
    fn given_invalid_upload_names_when_writing_then_each_is_rejected() {
        let dir = TestDir::new();
        let store = store(&dir);
        let mut names = vec![
            "".to_string(),
            ".".to_string(),
            "..".to_string(),
            ".hidden".to_string(),
            "../escape".to_string(),
            "dir/file".to_string(),
            "dir\\file".to_string(),
            "bad\0name".to_string(),
            "x".repeat(256),
        ];
        names.push("x".repeat(255) + "ä");
        for name in names {
            let result = store.write_upload(&name, &mut &b"data"[..], 4);
            assert!(result.is_err(), "name should be rejected: {name:?}");
        }
    }

    struct BrokenReader {
        calls: usize,
    }

    impl std::io::Read for BrokenReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.calls += 1;
            if self.calls == 1 {
                buf[..3].copy_from_slice(b"abc");
                Ok(3)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "client disconnected",
                ))
            }
        }
    }

    #[test]
    fn given_broken_upload_reader_when_writing_then_no_partial_file_is_listed() {
        let dir = TestDir::new();
        let store = store(&dir);
        let mut reader = BrokenReader { calls: 0 };
        assert!(store.write_upload("broken.txt", &mut reader, 10).is_err());
        assert!(reader.calls >= 2, "the upload body must actually be read");

        let listing = store.list("").unwrap_or_else(|e| panic!("{e}"));
        assert!(listing.files.is_empty());
        assert!(listing.dirs.is_empty(), "temp storage must stay hidden");
    }

    #[test]
    fn given_impossible_upload_length_when_writing_then_storage_is_rejected() {
        let dir = TestDir::new();
        let store = store(&dir);
        let result = store.write_upload("huge.bin", &mut &b""[..], u64::MAX);
        assert!(matches!(result, Err(FileError::InsufficientStorage(_))));
    }

    #[test]
    fn given_host_tree_when_listing_then_only_the_requested_directory_is_returned() {
        let dir = TestDir::new();
        std::fs::write(dir.path().join("visible.txt"), b"visible")
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join(".hidden"), b"hidden").unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(dir.path().join("folder")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("folder/nested.txt"), b"nested")
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(dir.path().join(".git")).unwrap_or_else(|e| panic!("{e}"));
        let store = store(&dir);

        let root = store.list("").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.path, "");
        assert_eq!(root.dirs.len(), 1);
        assert_eq!(root.dirs[0].name, "folder");
        assert_eq!(root.dirs[0].path, "folder");
        assert_eq!(root.files.len(), 1);
        assert_eq!(root.files[0].name, "visible.txt");

        let nested = store.list("folder").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(nested.path, "folder");
        assert_eq!(nested.files.len(), 1);
        assert_eq!(nested.files[0].path, "folder/nested.txt");
    }

    #[test]
    fn given_invalid_list_paths_when_listing_then_each_is_rejected() {
        let dir = TestDir::new();
        let store = store(&dir);
        for path in [
            "../",
            "/etc",
            ".hidden",
            "folder/../visible.txt",
            "folder//nested",
        ] {
            assert!(store.list(path).is_err(), "path should be rejected: {path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn given_symlink_inside_root_when_listing_then_it_is_skipped() {
        let dir = TestDir::new();
        std::fs::write(dir.path().join("visible.txt"), b"visible")
            .unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink("visible.txt", dir.path().join("link"))
            .unwrap_or_else(|e| panic!("{e}"));
        let store = store(&dir);
        let listing = store.list("").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listing.files.len(), 1);
        assert_eq!(listing.files[0].name, "visible.txt");
    }

    #[cfg(unix)]
    #[test]
    fn given_non_utf8_host_name_when_listing_then_it_is_skipped() {
        use std::os::unix::ffi::OsStringExt;

        let dir = TestDir::new();
        let name = std::ffi::OsString::from_vec(vec![b'f', 0xff]);
        std::fs::write(dir.path().join(name), b"not utf8").unwrap_or_else(|e| panic!("{e}"));
        let store = store(&dir);
        assert!(
            store
                .list("")
                .unwrap_or_else(|e| panic!("{e}"))
                .files
                .is_empty()
        );
    }

    fn read_download(store: &FileStore, path: &str, range: Option<&str>) -> (Download, Vec<u8>) {
        let mut download = store
            .open_download(path, range)
            .unwrap_or_else(|e| panic!("{e}"));
        let mut bytes = Vec::new();
        download
            .reader
            .read_to_end(&mut bytes)
            .unwrap_or_else(|e| panic!("{e}"));
        (download, bytes)
    }

    #[test]
    fn given_stored_file_when_downloading_without_range_then_all_bytes_are_returned() {
        let dir = TestDir::new();
        let store = store(&dir);
        store
            .write_upload("hello.txt", &mut &b"hello files"[..], 11)
            .unwrap_or_else(|e| panic!("{e}"));
        let (download, bytes) = read_download(&store, "hello.txt", None);
        assert_eq!(bytes, b"hello files");
        assert_eq!(download.info.size, 11);
        assert_eq!(download.start, 0);
        assert_eq!(download.length, 11);
        assert!(!download.partial);
    }

    #[test]
    fn given_single_range_when_downloading_then_requested_slice_is_returned() {
        let dir = TestDir::new();
        let store = store(&dir);
        store
            .write_upload("digits.txt", &mut &b"0123456789"[..], 10)
            .unwrap_or_else(|e| panic!("{e}"));
        for (range, start, length, expected) in [
            ("bytes=2-5", 2, 4, &b"2345"[..]),
            ("bytes=-3", 7, 3, &b"789"[..]),
            ("bytes=8-", 8, 2, &b"89"[..]),
            ("bytes=8-99", 8, 2, &b"89"[..]),
        ] {
            let (download, bytes) = read_download(&store, "digits.txt", Some(range));
            assert_eq!(download.start, start, "range: {range}");
            assert_eq!(download.length, length, "range: {range}");
            assert_eq!(bytes, expected, "range: {range}");
            assert!(download.partial, "range: {range}");
        }
    }

    #[test]
    fn given_invalid_or_unsatisfiable_range_when_downloading_then_it_is_rejected() {
        let dir = TestDir::new();
        let store = store(&dir);
        store
            .write_upload("digits.txt", &mut &b"0123456789"[..], 10)
            .unwrap_or_else(|e| panic!("{e}"));
        for range in ["bytes=5-2", "bytes=0-1,3-4", "items=0-1"] {
            assert!(matches!(
                store.open_download("digits.txt", Some(range)),
                Err(FileError::BadRequest(_))
            ));
        }
        for range in ["bytes=10-", "bytes=-0"] {
            assert!(matches!(
                store.open_download("digits.txt", Some(range)),
                Err(FileError::RangeNotSatisfiable(..))
            ));
        }
    }

    #[test]
    fn given_nested_file_when_downloading_then_it_works_but_invalid_paths_fail() {
        let dir = TestDir::new();
        std::fs::create_dir(dir.path().join("folder")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("folder/nested.txt"), b"nested")
            .unwrap_or_else(|e| panic!("{e}"));
        let store = store(&dir);
        let (_, bytes) = read_download(&store, "folder/nested.txt", None);
        assert_eq!(bytes, b"nested");
        for path in [
            "../secret",
            "/etc/passwd",
            ".hidden",
            "folder//nested.txt",
            "folder/../nested.txt",
        ] {
            assert!(store.open_download(path, None).is_err(), "path: {path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn given_symlink_when_downloading_then_it_is_not_followed() {
        let dir = TestDir::new();
        std::fs::write(dir.path().join("visible.txt"), b"visible")
            .unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink("visible.txt", dir.path().join("link"))
            .unwrap_or_else(|e| panic!("{e}"));
        let store = store(&dir);
        assert!(matches!(
            store.open_download("link", None),
            Err(FileError::NotFound(_))
        ));
    }
}
