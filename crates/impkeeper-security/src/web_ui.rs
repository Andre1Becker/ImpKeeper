//! Immutable in-memory web UI bundle served by the remote boundary (ADR 0156).
//!
//! The bundle is read once at startup. Requests only look up exact keys, so no
//! request reaches the file system.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::secret_input::open_regular_nofollow;

/// Largest number of files in one bundle.
pub const WEB_UI_MAX_FILES: usize = 128;
/// Largest number of directory entries (files and directories) walked.
pub const WEB_UI_MAX_ENTRIES: usize = 256;
/// Largest number of path segments of one bundle file.
pub const WEB_UI_MAX_DEPTH: usize = 4;
/// Largest size of one bundle file in bytes.
pub const WEB_UI_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Largest size of all bundle files together in bytes.
pub const WEB_UI_MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;

/// The bundle's meta policy plus the directives only a header can set.
pub(crate) const WEB_UI_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Startup refusal. It never carries a path or file content.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("web UI bundle refused")]
pub struct WebUiError;

pub(crate) struct WebUiAsset {
    pub(crate) content_type: &'static str,
    pub(crate) bytes: Vec<u8>,
}

/// A validated bundle keyed by absolute request path.
///
/// The bundle directory must be trusted: a writer controls the served script,
/// and a subdirectory swapped for a symlink during loading is not detected.
pub struct WebUiBundle {
    assets: HashMap<String, WebUiAsset>,
}

impl std::fmt::Debug for WebUiBundle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WebUiBundle")
            .field("files", &self.assets.len())
            .finish()
    }
}

struct Loader {
    assets: HashMap<String, WebUiAsset>,
    entries: usize,
    total_bytes: u64,
}

fn content_type(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "png" => "image/png",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

fn valid_name(name: &str) -> bool {
    !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Loader {
    fn walk(&mut self, dir: &Path, prefix: &str, depth: usize) -> Result<(), WebUiError> {
        for entry in std::fs::read_dir(dir).map_err(|_| WebUiError)? {
            let entry = entry.map_err(|_| WebUiError)?;
            self.entries += 1;
            if self.entries > WEB_UI_MAX_ENTRIES {
                return Err(WebUiError);
            }
            let name = entry.file_name().into_string().map_err(|_| WebUiError)?;
            if !valid_name(&name) || (depth == 1 && matches!(name.as_str(), "api" | "health")) {
                return Err(WebUiError);
            }
            // `DirEntry::file_type` does not follow symlinks.
            let kind = entry.file_type().map_err(|_| WebUiError)?;
            let key = format!("{prefix}/{name}");
            if kind.is_dir() {
                if depth >= WEB_UI_MAX_DEPTH {
                    return Err(WebUiError);
                }
                self.walk(&entry.path(), &key, depth + 1)?;
            } else if kind.is_file() {
                self.load_file(&entry.path(), key)?;
            } else {
                return Err(WebUiError);
            }
        }
        Ok(())
    }

    fn load_file(&mut self, path: &Path, key: String) -> Result<(), WebUiError> {
        let content_type = content_type(&key).ok_or(WebUiError)?;
        if self.assets.len() >= WEB_UI_MAX_FILES {
            return Err(WebUiError);
        }
        // A symlink or FIFO swapped in after the type check is refused.
        let file = open_regular_nofollow(path).map_err(|_| WebUiError)?;
        let mut bytes = Vec::new();
        file.take(WEB_UI_MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| WebUiError)?;
        let size = bytes.len() as u64;
        self.total_bytes += size;
        if size > WEB_UI_MAX_FILE_BYTES || self.total_bytes > WEB_UI_MAX_TOTAL_BYTES {
            return Err(WebUiError);
        }
        self.assets.insert(
            key,
            WebUiAsset {
                content_type,
                bytes,
            },
        );
        Ok(())
    }
}

impl WebUiBundle {
    /// Read the whole bundle, refusing anything outside the fixed rules.
    pub fn load(dir: &Path) -> Result<Self, WebUiError> {
        // A trailing separator would make `symlink_metadata` follow a symlink.
        let dir: PathBuf = dir.components().collect();
        let metadata = std::fs::symlink_metadata(&dir).map_err(|_| WebUiError)?;
        if !metadata.file_type().is_dir() {
            return Err(WebUiError);
        }
        let mut loader = Loader {
            assets: HashMap::new(),
            entries: 0,
            total_bytes: 0,
        };
        loader.walk(&dir, "", 1)?;
        if !loader.assets.contains_key("/index.html") {
            return Err(WebUiError);
        }
        Ok(Self {
            assets: loader.assets,
        })
    }

    /// Exact lookup without decoding or normalization; `/` is the index page.
    pub(crate) fn asset(&self, path: &str) -> Option<&WebUiAsset> {
        let key = if path == "/" { "/index.html" } else { path };
        self.assets.get(key)
    }

    /// Bytes of the bundle's index page; `load` requires `/index.html`.
    /// Read-only accessor for the installation doctor.
    pub fn index_html(&self) -> Option<&[u8]> {
        self.asset("/index.html")
            .map(|asset| asset.bytes.as_slice())
    }

    /// Whether the bundle holds an asset at exactly this request path (`/` is
    /// the index page). Read-only lookup for the installation doctor.
    pub fn has_asset(&self, path: &str) -> bool {
        self.asset(path).is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn opening_refuses_a_symlink_or_fifo_that_appeared_after_the_type_check() {
        let dir = bundle_dir();
        let load = |name: &str| {
            let mut loader = Loader {
                assets: HashMap::new(),
                entries: 0,
                total_bytes: 0,
            };
            loader.load_file(&dir.path().join(name), format!("/{name}"))
        };
        assert_eq!(load("index.html"), Ok(()), "positive control");
        symlink(dir.path().join("index.html"), dir.path().join("swap.html")).expect("link");
        assert_eq!(load("swap.html"), Err(WebUiError));
        let fifo = dir.path().join("pipe.js");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.expect("mkfifo").success());
        assert_eq!(load("pipe.js"), Err(WebUiError));
    }

    fn bundle_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("index.html"), b"<!doctype html>").expect("index");
        std::fs::create_dir(dir.path().join("assets")).expect("assets");
        std::fs::write(dir.path().join("assets/app-1.js"), b"export {};").expect("js");
        dir
    }

    fn refused(change: impl FnOnce(&Path)) {
        let dir = bundle_dir();
        assert!(WebUiBundle::load(dir.path()).is_ok(), "positive control");
        change(dir.path());
        assert_eq!(WebUiBundle::load(dir.path()).err(), Some(WebUiError));
    }

    fn sized(path: &Path, size: u64) {
        File::create(path)
            .and_then(|file| file.set_len(size))
            .expect("sized file");
    }

    #[test]
    fn loads_bytes_and_types_and_looks_up_exact_paths_only() {
        let dir = bundle_dir();
        let bundle = WebUiBundle::load(dir.path()).expect("bundle");
        let index = bundle.asset("/").expect("root");
        assert_eq!(index.bytes, b"<!doctype html>");
        assert_eq!(index.content_type, "text/html; charset=utf-8");
        assert!(bundle.asset("/index.html").is_some());
        let script = bundle.asset("/assets/app-1.js").expect("script");
        assert_eq!(script.bytes, b"export {};");
        assert_eq!(script.content_type, "text/javascript; charset=utf-8");
        for path in [
            "",
            "//",
            "//index.html",
            "/./index.html",
            "/assets",
            "/assets/",
            "/assets//app-1.js",
            "/assets/../index.html",
            "/assets/%2e%2e/index.html",
            "/%69ndex.html",
            "/INDEX.HTML",
            "/index.html/",
            "assets/app-1.js",
            "/etc/passwd",
        ] {
            assert!(bundle.asset(path).is_none(), "served {path:?}");
        }
    }

    #[test]
    fn refuses_missing_or_non_directory_roots_and_a_missing_index() {
        let dir = bundle_dir();
        assert!(WebUiBundle::load(&dir.path().join("absent")).is_err());
        assert!(WebUiBundle::load(&dir.path().join("index.html")).is_err());
        refused(|root| std::fs::remove_file(root.join("index.html")).expect("remove"));
    }

    #[test]
    fn refuses_symlinks_including_the_root_with_a_trailing_separator() {
        refused(|root| {
            symlink(root.join("index.html"), root.join("link.html")).expect("file link");
        });
        refused(|root| symlink(root.join("assets"), root.join("more")).expect("dir link"));
        let dir = bundle_dir();
        let outer = tempfile::tempdir().expect("outer");
        let link = outer.path().join("ui");
        symlink(dir.path(), &link).expect("root link");
        assert!(WebUiBundle::load(&link).is_err());
        assert!(WebUiBundle::load(&link.join("")).is_err());
    }

    #[test]
    fn refuses_names_types_and_reserved_entries() {
        for name in [
            "token",
            "service.sqlite",
            "key.pem",
            "app.js.map",
            "a.HTML",
            ".env.js",
            "with space.js",
            "api",
            "health",
        ] {
            refused(|root| std::fs::write(root.join(name), b"x").expect("write"));
        }
        refused(|root| std::fs::create_dir(root.join("api")).expect("api dir"));
        refused(|root| {
            std::os::unix::net::UnixListener::bind(root.join("s.js")).expect("socket");
        });
    }

    #[test]
    fn enforces_depth_count_entry_and_size_bounds() {
        let dir = bundle_dir();
        std::fs::create_dir_all(dir.path().join("a/b/c")).expect("depth");
        std::fs::write(dir.path().join("a/b/c/deep.js"), b"x").expect("deep");
        assert!(WebUiBundle::load(dir.path()).is_ok(), "four segments");
        refused(|root| std::fs::create_dir_all(root.join("a/b/c/d")).expect("too deep"));

        let dir = bundle_dir();
        for index in 0..WEB_UI_MAX_FILES - 2 {
            std::fs::write(dir.path().join(format!("f{index}.js")), b"x").expect("file");
        }
        assert!(WebUiBundle::load(dir.path()).is_ok(), "file limit");
        std::fs::write(dir.path().join("one-more.js"), b"x").expect("file");
        assert!(WebUiBundle::load(dir.path()).is_err());

        refused(|root| {
            for index in 0..WEB_UI_MAX_ENTRIES {
                std::fs::create_dir(root.join(format!("d{index}"))).expect("dir");
            }
        });

        let dir = bundle_dir();
        sized(&dir.path().join("big.svg"), WEB_UI_MAX_FILE_BYTES);
        assert!(WebUiBundle::load(dir.path()).is_ok(), "size limit");
        refused(|root| sized(&root.join("big.svg"), WEB_UI_MAX_FILE_BYTES + 1));
        refused(|root| {
            for index in 0..4 {
                sized(&root.join(format!("big{index}.svg")), WEB_UI_MAX_FILE_BYTES);
            }
        });
    }
}
