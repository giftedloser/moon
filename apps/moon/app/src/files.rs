//! The file boundary. Moon reads only what you gave it: files and folders
//! you opened or added (the roots), and nothing above them. Every path is
//! made canonical before it is checked, so `..` and links can't step
//! outside a root. Writes are atomic: a crash or a full disk leaves either
//! the old file or the new one, never half of each.

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Larger files are refused: an editor isn't the tool for them.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
/// Folder scans stop this deep and after this many entries.
pub const MAX_DEPTH: usize = 32;
pub const MAX_ENTRIES: usize = 20_000;

/// What a document is, from its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Markdown,
    Html,
    Text,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "md" | "markdown" => Kind::Markdown,
            "html" | "htm" => Kind::Html,
            "txt" => Kind::Text,
            _ => return None,
        })
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Markdown => "md",
            Kind::Html => "html",
            Kind::Text => "txt",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Markdown => "Markdown",
            Kind::Html => "HTML",
            Kind::Text => "Text",
        }
    }

    /// Every kind has a rendered view (text gets a reading view).
    pub fn renders(self) -> bool {
        true
    }
}

pub fn supported(path: &Path) -> bool {
    Kind::of(path).is_some()
}

/// Canonical form without Windows' `\\?\` prefix, so paths compare and
/// display the way people write them.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(path)?;
    Ok(strip_verbatim(&c))
}

pub fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// The roots you've given Moon. Reads are allowed beneath a folder root,
/// or of a file root itself.
#[derive(Default, Debug, Clone)]
pub struct Roots {
    folders: Vec<PathBuf>,
    files: HashSet<PathBuf>,
}

impl Roots {
    /// Allow a file or folder (already canonical).
    pub fn allow(&mut self, path: &Path, is_dir: bool) {
        if is_dir {
            if !self.folders.iter().any(|f| f == path) {
                self.folders.push(path.to_path_buf());
            }
        } else {
            self.files.insert(path.to_path_buf());
        }
    }

    pub fn allows(&self, path: &Path) -> bool {
        self.files.contains(path) || self.folders.iter().any(|f| path.starts_with(f))
    }
}

#[derive(Debug)]
pub enum ReadError {
    NotAllowed,
    NotAFile,
    TooLarge(u64),
    Unsupported,
    Io(std::io::Error),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotAllowed => write!(f, "That file isn't in a folder you've opened."),
            ReadError::NotAFile => write!(f, "That isn't a file."),
            ReadError::TooLarge(n) => write!(
                f,
                "The file is {:.1} MB; Moon opens files up to 32 MB.",
                *n as f64 / 1_048_576.0
            ),
            ReadError::Unsupported => write!(f, "Moon opens .md, .html and .txt files."),
            ReadError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Read a document's bytes after checking it against the roots.
pub fn read(roots: &Roots, path: &Path) -> Result<(Vec<u8>, Option<SystemTime>), ReadError> {
    let path = canonical(path).map_err(ReadError::Io)?;
    if !roots.allows(&path) {
        return Err(ReadError::NotAllowed);
    }
    if !supported(&path) {
        return Err(ReadError::Unsupported);
    }
    let meta = std::fs::metadata(&path).map_err(ReadError::Io)?;
    if !meta.is_file() {
        return Err(ReadError::NotAFile);
    }
    if meta.len() > MAX_BYTES {
        return Err(ReadError::TooLarge(meta.len()));
    }
    let bytes = std::fs::read(&path).map_err(ReadError::Io)?;
    Ok((bytes, meta.modified().ok()))
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Write `bytes` to `path` atomically: a temporary sibling, flushed to
/// disk, then swapped in with one rename (on Windows `MoveFileExW` with
/// write-through). A link at `path` is followed, so the file it points to
/// is replaced rather than the link.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, false)
}

fn write_atomic_with(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(std::io::Error::other("larger than 32 MB"));
    }
    let target = match std::fs::canonicalize(path) {
        Ok(p) => strip_verbatim(&p),
        Err(_) => path.to_path_buf(),
    };
    let dir = target
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!(".moon-write-{}-{nanos}.tmp", std::process::id()));
    let result = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            // Owner-only from the first byte, not after the fact.
            opts.mode(0o600);
        }
        let _ = private;
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        // Keep the original's permissions (read-only bits, Unix modes).
        if let (false, Ok(meta)) = (private, std::fs::metadata(&target)) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        replace(&tmp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (a, b) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated wide strings that outlive the call.
    let ok = unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)?;
    if let Some(dir) = to.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Write Moon's own data (session, library): atomic, and readable only by
/// you. Windows keeps per-user app data owner-only already; on Unix the
/// file is made 0600.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    write_atomic_with(path, bytes, true)
}

/// A folder or file in the sidebar tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub children: Option<Vec<Entry>>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.children.is_some()
    }

    /// Every file under this entry (itself, for a file).
    pub fn files(&self) -> Vec<&Entry> {
        let mut out = Vec::new();
        fn walk<'a>(e: &'a Entry, out: &mut Vec<&'a Entry>) {
            match &e.children {
                Some(c) => c.iter().for_each(|c| walk(c, out)),
                None => out.push(e),
            }
        }
        walk(self, &mut out);
        out
    }
}

/// Scan a folder for documents. Folders first, then files, by name; stops
/// at [`MAX_DEPTH`] and [`MAX_ENTRIES`] and never follows a link back into
/// a folder it has seen. Returns a warning when a limit cut it short.
pub fn scan(root: &Path) -> (Entry, Option<String>) {
    let mut seen = HashSet::new();
    let mut count = 0usize;
    let mut warning = None;
    let entry = scan_dir(root, 0, &mut seen, &mut count, &mut warning);
    (entry, warning)
}

fn scan_dir(
    dir: &Path,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
    count: &mut usize,
    warning: &mut Option<String>,
) -> Entry {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned());
    let mut children = Vec::new();
    let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !seen.insert(real) {
        return Entry {
            name,
            path: dir.to_path_buf(),
            children: Some(children),
        };
    }
    if depth >= MAX_DEPTH {
        *warning = Some(format!("Stopped {MAX_DEPTH} folders deep."));
    } else if let Ok(rd) = std::fs::read_dir(dir) {
        let mut items: Vec<(bool, String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let ft = e.file_type().ok()?;
                let is_dir = ft.is_dir() || (ft.is_symlink() && path.is_dir());
                (is_dir || supported(&path)).then_some((is_dir, name, path))
            })
            .collect();
        items.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        });
        for (is_dir, name, path) in items {
            if *count >= MAX_ENTRIES {
                *warning = Some(format!(
                    "Showing the first {MAX_ENTRIES} items in this folder."
                ));
                break;
            }
            *count += 1;
            if is_dir {
                let child = scan_dir(&path, depth + 1, seen, count, warning);
                // Folders with no documents anywhere below stay out of the way.
                if child.children.as_ref().is_some_and(|c| !c.is_empty()) {
                    children.push(child);
                }
            } else {
                children.push(Entry {
                    name,
                    path,
                    children: None,
                });
            }
        }
    }
    Entry {
        name,
        path: dir.to_path_buf(),
        children: Some(children),
    }
}

/// A path written inside a document (an image, a link, a page's asset),
/// made safe to join to the document's folder: no drive, no root, no UNC
/// share, no stream. Anything else would make Windows reach outside the
/// folder before any check could run (a `\\host\share` path even opens an
/// SMB connection and offers your credentials). Leading single slashes are
/// taken as the folder itself.
pub fn safe_relative(rel: &str) -> Option<PathBuf> {
    if rel.is_empty()
        || rel.contains(':')
        || rel.contains('\0')
        || rel.starts_with("\\\\")
        || rel.starts_with("//")
        || rel.starts_with("/\\")
        || rel.starts_with("\\/")
    {
        return None;
    }
    let trimmed = rel.trim_start_matches(['/', '\\']);
    let p = PathBuf::from(trimmed);
    let plain = p.components().all(|c| {
        matches!(
            c,
            std::path::Component::Normal(_)
                | std::path::Component::CurDir
                | std::path::Component::ParentDir
        )
    });
    (plain && !trimmed.is_empty()).then_some(p)
}

/// A name safe to save as: characters Windows forbids become `-`.
pub fn safe_file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    trimmed.chars().take(80).collect()
}

/// Add the kind's extension unless the name already has a supported one.
pub fn with_extension(name: &str, kind: Kind) -> String {
    if supported(Path::new(name)) {
        name.to_string()
    } else {
        format!("{name}.{}", kind.extension())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_relative_paths() {
        assert_eq!(safe_relative("img/a.png"), Some(PathBuf::from("img/a.png")));
        assert_eq!(
            safe_relative("/img/a.png"),
            Some(PathBuf::from("img/a.png"))
        );
        assert_eq!(safe_relative("../a.png"), Some(PathBuf::from("../a.png")));
        for bad in [
            "\\\\host\\share\\a.png",
            "//host/share/a.png",
            "/\\host\\a.png",
            "C:\\x.png",
            "C:x.png",
            "a.png:stream",
            "",
        ] {
            assert_eq!(safe_relative(bad), None, "{bad}");
        }
    }

    #[test]
    fn kinds_and_names() {
        assert_eq!(Kind::of(Path::new("a.MD")), Some(Kind::Markdown));
        assert_eq!(Kind::of(Path::new("a.htm")), Some(Kind::Html));
        assert_eq!(Kind::of(Path::new("a.rs")), None);
        assert_eq!(safe_file_name(" a/b:c? "), "a-b-c-");
        assert_eq!(with_extension("notes", Kind::Text), "notes.txt");
        assert_eq!(with_extension("x.md", Kind::Text), "x.md");
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\x\y.md")),
            PathBuf::from(r"C:\x\y.md")
        );
    }

    #[test]
    fn roots_allow_only_beneath() {
        let mut r = Roots::default();
        r.allow(Path::new("/docs"), true);
        r.allow(Path::new("/one.md"), false);
        assert!(r.allows(Path::new("/docs/a/b.md")));
        assert!(r.allows(Path::new("/one.md")));
        assert!(!r.allows(Path::new("/docsx/a.md")));
        assert!(!r.allows(Path::new("/two.md")));
    }

    #[test]
    fn atomic_write_replaces_and_scan_finds() {
        let dir = std::env::temp_dir().join(format!("moon-files-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let f = dir.join("a.md");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        std::fs::write(dir.join("sub").join("b.txt"), "x").unwrap();
        std::fs::write(dir.join("skip.rs"), "x").unwrap();
        let (tree, warn) = scan(&dir);
        assert!(warn.is_none());
        let names: Vec<_> = tree.files().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, vec!["b.txt", "a.md"]);
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
