//! The files below the input directory: finding and reading them, and writing the output.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::problem::InputFile;

/// A file that could not be used, by its path below the input directory.
#[derive(Debug, PartialEq, Eq)]
pub enum SourceError {
    CannotRead(String),
    CannotWrite(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CannotRead(file) => write!(f, "cannot read {file}"),
            Self::CannotWrite(file) => write!(f, "cannot write {file}"),
        }
    }
}

impl std::error::Error for SourceError {}

/// The input directory.
#[derive(Debug)]
pub struct Source {
    dir: PathBuf,
    /// Whether to tell of each file on standard error.
    verbose: bool,
}

impl Source {
    pub fn new(dir: impl Into<PathBuf>, verbose: bool) -> Self {
        Self {
            dir: dir.into(),
            verbose,
        }
    }

    pub fn read(&self, file: &InputFile) -> Result<String, SourceError> {
        let name = file.to_string();
        let text = fs::read_to_string(self.dir.join(&name));
        if self.verbose {
            let progress = match &text {
                Ok(text) => format!("read {name}, {} bytes", text.len()),
                Err(error) => format!("could not read {name}: {error}"),
            };
            // Progress that cannot be shown is no reason to stop.
            let _ = writeln!(io::stderr(), "{progress}");
        }
        text.map_err(|_| SourceError::CannotRead(name))
    }

    /// The usage files, in the byte order of their names. There are none without a `usage`
    /// directory.
    pub fn usage_files(&self) -> Result<Vec<InputFile>, SourceError> {
        let list = || -> io::Result<Vec<String>> {
            fs::read_dir(self.dir.join("usage"))?
                .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                .collect()
        };
        let mut names = match list() {
            Ok(names) => names,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(SourceError::CannotRead("usage".to_owned())),
        };
        names.retain(|name| name.ends_with(".txt"));
        names.sort();
        Ok(names.into_iter().map(InputFile::Usage).collect())
    }

    /// Reads files with up to `jobs` workers, which also put each text through `parse`. The
    /// results are in the order of `files`. A file that cannot be read does not stop the others;
    /// the error is for the first such file.
    pub fn read_all<T: Send>(
        &self,
        files: &[InputFile],
        jobs: usize,
        parse: impl Fn(&InputFile, &str) -> T + Sync,
    ) -> Result<Vec<T>, SourceError> {
        let next = AtomicUsize::new(0);
        let done = Mutex::new(Vec::with_capacity(files.len()));
        thread::scope(|scope| {
            for _ in 0..jobs.min(files.len()) {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = files.get(at) else { break };
                        let result = self.read(file).map(|text| parse(file, &text));
                        done.lock()
                            .expect("no worker panics with the lock")
                            .push((at, result));
                    }
                });
            }
        });
        let mut done = done.into_inner().expect("no worker panics with the lock");
        done.sort_by_key(|(at, _)| *at);
        done.into_iter().map(|(_, result)| result).collect()
    }

    /// Writes a file at a path below the input directory, and makes the directories it needs.
    pub fn write(&self, path: &str, text: &str) -> Result<(), SourceError> {
        let target = self.dir.join(path);
        let write = || -> io::Result<()> {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&target, text)
        };
        write().map_err(|_| SourceError::CannotWrite(path.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn usage(name: &str) -> InputFile {
        InputFile::Usage(name.to_owned())
    }

    #[test]
    fn usage_files_are_sorted_and_end_in_txt() {
        let dir = Scratch::new("source-list");
        for name in ["b.txt", "a-1.txt", "a.txt", "README", "c.txt.bak"] {
            dir.write(&format!("usage/{name}"), "");
        }
        let files = Source::new(dir.path(), false).usage_files();
        assert_eq!(
            files,
            Ok(vec![usage("a-1.txt"), usage("a.txt"), usage("b.txt")])
        );
    }

    #[test]
    fn usage_may_be_missing_but_not_a_file() {
        let dir = Scratch::new("source-usage");
        let source = Source::new(dir.path(), false);
        assert_eq!(source.usage_files(), Ok(Vec::new()));
        dir.write("usage", "");
        assert_eq!(
            source.usage_files(),
            Err(SourceError::CannotRead("usage".to_owned()))
        );
    }

    #[test]
    fn results_keep_the_order_of_the_files() {
        let dir = Scratch::new("source-order");
        let files: Vec<InputFile> = (10..40).map(|n| usage(&format!("{n}.txt"))).collect();
        for file in &files {
            dir.write(&file.to_string(), &file.to_string());
        }
        let source = Source::new(dir.path(), false);
        let expected: Vec<String> = files.iter().map(ToString::to_string).collect();
        for jobs in [1, 4, 64] {
            assert_eq!(
                source
                    .read_all(&files, jobs, |_, text| text.to_owned())
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn the_first_file_that_fails_is_named_and_the_others_are_read() {
        let dir = Scratch::new("source-fail");
        dir.write("usage/a.txt", "");
        dir.write("usage/d.txt", "");
        let files = ["a.txt", "b.txt", "c.txt", "d.txt"].map(usage);
        let read = AtomicUsize::new(0);
        let result = Source::new(dir.path(), false).read_all(&files, 2, |_, _| {
            read.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(
            result,
            Err(SourceError::CannotRead("usage/b.txt".to_owned()))
        );
        assert_eq!(read.into_inner(), 2);
    }

    #[test]
    fn writing_makes_directories_and_replaces_files() {
        let dir = Scratch::new("source-write");
        let source = Source::new(dir.path(), false);
        source.write("out/2026-01/a.txt", "long text").unwrap();
        source.write("out/2026-01/a.txt", "new").unwrap();
        assert_eq!(dir.read("out/2026-01/a.txt"), "new");
        let path = "out/2026-01/a.txt/b.txt";
        assert_eq!(
            source.write(path, ""),
            Err(SourceError::CannotWrite(path.to_owned()))
        );
    }
}
