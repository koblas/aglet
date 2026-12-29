//! A directory for the tests that need the disk.

use std::fs;
use std::path::{Path, PathBuf};

/// A directory of its own for one test, removed at the end of it.
pub struct Scratch(PathBuf);

impl Scratch {
    /// `name` must not be used by another test.
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tariff-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A directory left behind does no harm, and a panic here would hide the test's own.
        let _ = fs::remove_dir_all(&self.0);
    }
}
