//! What `agl api --diff` and `agl oracle-diff` read from git: a commit, the
//! files in it, and what has changed since. Nothing is checked out.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How a path differs from a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Touched {
    Added,
    Changed,
    Removed,
}

impl Touched {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Touched::Added => "added",
            Touched::Changed => "changed",
            Touched::Removed => "removed",
        }
    }
}

/// The most symbolic links one path is followed through, as Linux has it.
const MAX_LINKS: usize = 40;

/// A commit, as a directory inside its repository sees it. Every failure is
/// the text of a usage error.
pub(crate) struct Commit {
    root: PathBuf,
    /// As it was asked for.
    rev: String,
    id: String,
    /// The directory inside the repository: empty, or ending in `/`.
    prefix: String,
    /// The object of each regular file of the commit, by its path from the
    /// top of the repository.
    files: BTreeMap<String, String>,
    /// Where each symbolic link of it points, by its path.
    links: BTreeMap<String, String>,
}

impl Commit {
    /// The commit `rev` names, for the directory `root`.
    pub(crate) fn open(root: &Path, rev: &str) -> Result<Commit, String> {
        // Options end before a `rev` that starts with `-`.
        let id = format!("{rev}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", &id];
        let out = output(root, &args)?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(match why.trim() {
                "" => format!("unknown revision `{rev}`"),
                why => format!("git rev-parse: {why}"),
            });
        }
        let id = line(&out.stdout);
        let prefix = line(&git(root, &["rev-parse", "--show-prefix"])?);
        // `-z`: names unquoted, so a non-ASCII path is not dropped.
        let listed = git(root, &["ls-tree", "-r", "-z", "--full-tree", &id])?;
        let (mut files, mut links) = (BTreeMap::new(), Vec::new());
        for entry in text(&listed).split('\0') {
            // `<mode> <type> <object>\t<path>`.
            let Some((head, path)) = entry.split_once('\t') else {
                continue;
            };
            let object = head.rsplit(' ').next().unwrap_or_default().to_string();
            match head.split(' ').next() {
                Some("100644" | "100755") => {
                    files.insert(path.to_string(), object);
                }
                Some("120000") => links.push((path.to_string(), object)),
                // A submodule, whose files are in no commit of this
                // repository.
                _ => {}
            }
        }
        let mut commit = Commit {
            root: root.to_path_buf(),
            rev: rev.to_string(),
            id,
            prefix,
            files,
            links: BTreeMap::new(),
        };
        if !links.is_empty() {
            let ids: Vec<&str> = links.iter().map(|(_, id)| id.as_str()).collect();
            let targets = commit.objects(&ids)?;
            commit.links = (links.into_iter().zip(targets))
                .map(|((path, _), target)| (path, text(&target)))
                .collect();
        }
        Ok(commit)
    }

    /// `path`, from the top of the repository, with each symbolic link on
    /// its way followed inside the commit; `None` when one leaves the
    /// repository, or they loop.
    fn resolve(&self, path: &str) -> Option<String> {
        let segments = |path: &str| path.split('/').rev().map(str::to_string).collect();
        let mut todo: Vec<String> = segments(path);
        let mut done: Vec<String> = Vec::new();
        let mut left = MAX_LINKS;
        while let Some(seg) = todo.pop() {
            match seg.as_str() {
                "" | "." => continue,
                ".." => {
                    done.pop()?;
                    continue;
                }
                _ => done.push(seg),
            }
            if let Some(target) = self.links.get(&done.join("/")) {
                left = left.checked_sub(1)?;
                if target.starts_with('/') {
                    return None;
                }
                done.pop();
                let target: Vec<String> = segments(target);
                todo.extend(target);
            }
        }
        Some(done.join("/"))
    }

    /// Whether the commit has a file or a link below directory `dir`
    /// ([`Commit::inside`]).
    pub(crate) fn has(&self, dir: &str) -> bool {
        let dir = format!("{}/", self.resolve(dir).unwrap_or_default());
        let below = |path: &String| dir == "/" || path.starts_with(&dir);
        self.files.keys().any(below) || self.links.keys().any(below)
    }

    /// The path from the top of the repository of directory `rel`, relative
    /// to this one; empty, or ending in `/`. `None` when it is outside.
    pub(crate) fn inside(&self, rel: &str) -> Option<String> {
        let mut at: Vec<&str> = self.prefix.split('/').filter(|s| !s.is_empty()).collect();
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    at.pop()?;
                }
                seg => at.push(seg),
            }
        }
        Some(at.iter().flat_map(|s| [*s, "/"]).collect())
    }

    /// The files below directory `dir` ([`Commit::inside`]) whose path from
    /// it passes `keep`, each with its bytes, by path. As in the working
    /// tree, a link to a file is that file, and `dir`, its `src` and its
    /// `spec` may be links, but no other directory.
    pub(crate) fn read(
        &self,
        dir: &str,
        keep: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let follow = |path: &str| {
            self.resolve(path).ok_or_else(|| {
                let (path, rev) = (path.trim_end_matches('/'), &self.rev);
                format!(
                    "cannot read `{path}` at `{rev}`: its symbolic link leaves the repository or loops"
                )
            })
        };
        let below = |dir: String| match dir.as_str() {
            "" => dir,
            _ => format!("{dir}/"),
        };
        let dir = below(follow(dir)?);
        // Each directory read, and its path from `dir`.
        let mut dirs = vec![(dir.clone(), "")];
        for top in ["src/", "spec/"] {
            let link = format!("{dir}{}", top.trim_end_matches('/'));
            if self.links.contains_key(&link) {
                dirs.push((below(follow(&link)?), top));
            }
        }
        let mut found: BTreeMap<String, &str> = BTreeMap::new();
        for (dir, top) in &dirs {
            for (path, id) in self.files.range(dir.clone()..) {
                let Some(rel) = path.strip_prefix(dir.as_str()) else {
                    break;
                };
                let rel = format!("{top}{rel}");
                if keep(&rel) {
                    found.insert(rel, id);
                }
            }
            for path in self.links.range(dir.clone()..).map(|(path, _)| path) {
                let Some(rel) = path.strip_prefix(dir.as_str()) else {
                    break;
                };
                let rel = format!("{top}{rel}");
                if keep(&rel) {
                    let id = self.files.get(&follow(path)?).ok_or_else(|| {
                        let rev = &self.rev;
                        format!(
                            "cannot read `{path}` at `{rev}`: its symbolic link names no file there"
                        )
                    })?;
                    found.insert(rel, id);
                }
            }
        }
        let ids: Vec<&str> = found.values().copied().collect();
        let bytes = self.objects(&ids)?;
        Ok(found.into_keys().zip(bytes).collect())
    }

    /// The bytes of each object of `ids`.
    fn objects(&self, ids: &[&str]) -> Result<Vec<Vec<u8>>, String> {
        let failed = |e: std::io::Error| format!("git cat-file: {e}");
        let mut child = command(&self.root, &["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let asked: String = ids.iter().flat_map(|id| [*id, "\n"]).collect();
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("git cat-file: no pipe".to_string());
        };
        // git answers while it still reads, so writing waits for nobody.
        let writer = std::thread::spawn(move || stdin.write_all(asked.as_bytes()));
        let mut stdout = BufReader::new(stdout);
        let mut all = Vec::with_capacity(ids.len());
        for id in ids {
            all.push(blob(&mut stdout, id)?);
        }
        // Every answer was read, so how git ends adds nothing.
        let _ = writer.join();
        let _ = child.wait();
        Ok(all)
    }

    /// Each path below the directory whose file differs from the commit's,
    /// and each new one that `patterns` may match, one that git ignores
    /// included.
    pub(crate) fn touched(&self, patterns: &[String]) -> Result<BTreeMap<String, Touched>, String> {
        let diff = [
            "diff",
            "--name-status",
            "--no-renames",
            "--no-ext-diff",
            "-z",
            "--relative",
            &self.id,
            "--",
            ".",
        ];
        let listed = git(&self.root, &diff)?;
        let listed = text(&listed);
        let mut fields = listed.split('\0');
        let mut out = BTreeMap::new();
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let how = match status {
                "A" => Touched::Added,
                "D" => Touched::Removed,
                _ => Touched::Changed,
            };
            out.insert(path.to_string(), how);
        }
        // A pattern that leads out of the directory names nothing in it, and
        // git refuses it. A `[` or a `\` is itself in the manifest.
        let out_of_it =
            |p: &&String| p.is_empty() || p.starts_with('/') || p.split('/').any(|s| s == "..");
        let specs: Vec<String> = (patterns.iter().filter(|p| !out_of_it(p)))
            .map(|p| format!(":(glob){}", p.replace('\\', "\\\\").replace('[', "\\[")))
            .collect();
        let mut others = vec!["ls-files", "-z", "--others", "--"];
        others.extend(specs.iter().map(String::as_str));
        // Without a pattern git would list every file.
        let listed = if specs.is_empty() {
            Vec::new()
        } else {
            git(&self.root, &others)?
        };
        for path in text(&listed).split('\0').filter(|p| !p.is_empty()) {
            // One that git no longer tracks is not new.
            let was = self.files.contains_key(&format!("{}{path}", self.prefix));
            let how = if was {
                Touched::Changed
            } else {
                Touched::Added
            };
            out.insert(path.to_string(), how);
        }
        Ok(out)
    }
}

/// The next answer of `git cat-file --batch`, for object `id`: `<object>
/// blob <size>`, the bytes, and a line break.
fn blob(from: &mut impl BufRead, id: &str) -> Result<Vec<u8>, String> {
    let failed = |e: std::io::Error| format!("git cat-file: {e}");
    let mut head = String::new();
    from.read_line(&mut head).map_err(failed)?;
    let size = (head.trim_end().rsplit(' ').next()).and_then(|n| n.parse::<u64>().ok());
    let Some(size) = size else {
        return Err(format!("git cat-file: cannot read object {id}"));
    };
    let mut bytes = Vec::new();
    let read = from
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if read as u64 != size + 1 {
        return Err(format!("git cat-file: object {id} is cut short"));
    }
    bytes.pop();
    Ok(bytes)
}

fn command(root: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(root).args(args);
    c
}

fn output(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    command(root, args)
        .output()
        .map_err(|e| format!("git: {e}"))
}

/// What `git <args>` prints in `root`.
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = output(root, args)?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(format!("git {}: {}", args.join(" "), why.trim()))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The one line git printed.
fn line(bytes: &[u8]) -> String {
    text(bytes).trim_end_matches(['\n', '\r']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_that_is_cut_short_is_an_error() {
        let read = |answer: &str| blob(&mut answer.as_bytes(), "1a");
        assert_eq!(read("1a blob 3\nabc\n"), Ok(b"abc".to_vec()));
        for cut in ["1a blob 3\nabc", "1a blob 3\na", "1a missing\n", ""] {
            assert!(read(cut).is_err(), "{cut:?}");
        }
    }

    #[test]
    fn links_are_followed_inside_the_commit() {
        let links = [
            ("src/a.agl", "../shared/a.agl"),
            ("vendor", "other/deps"),
            ("other/up", ".."),
            ("out", "../x"),
            ("abs", "/etc/x"),
            ("loop", "loop"),
        ];
        let commit = Commit {
            root: PathBuf::new(),
            rev: String::new(),
            id: String::new(),
            prefix: String::new(),
            files: BTreeMap::new(),
            links: links.map(|(a, b)| (a.to_string(), b.to_string())).into(),
        };
        let at = |path: &str| commit.resolve(path);
        assert_eq!(at("src/a.agl").as_deref(), Some("shared/a.agl"));
        assert_eq!(at("vendor/lib/x").as_deref(), Some("other/deps/lib/x"));
        assert_eq!(at("other/up/vendor/x").as_deref(), Some("other/deps/x"));
        assert_eq!(at("plain/x").as_deref(), Some("plain/x"));
        for path in ["out", "abs", "loop", "out/y"] {
            assert_eq!(at(path), None, "{path}");
        }
    }
}
