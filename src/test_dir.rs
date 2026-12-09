//! Private, automatically removed directories for filesystem tests on macOS.
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

pub struct TempDir(PathBuf);

pub fn tempdir() -> io::Result<TempDir> {
    let mut template = std::env::temp_dir()
        .join("dsd-rust-test.XXXXXX")
        .into_os_string()
        .into_vec();
    template.push(0);
    // SAFETY: a writable, NUL-terminated template with mkdtemp's six-X suffix.
    if unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) }.is_null() {
        return Err(io::Error::last_os_error());
    }
    template.pop();
    Ok(TempDir(OsString::from_vec(template).into()))
}

impl TempDir {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
