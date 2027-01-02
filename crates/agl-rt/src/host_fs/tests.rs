use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// A fresh directory tree under the target's temporary directory, removed
/// when dropped.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Tree {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("agl-rt-fs-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tree(d)
    }

    fn file(&self, p: &str, s: &str) {
        let at = self.0.join(p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, s).unwrap();
    }

    fn link(&self, p: &str, target: &str) {
        std::os::unix::fs::symlink(target, self.0.join(p)).unwrap();
    }

    fn path(&self, p: &str) -> String {
        self.0.join(p).to_string_lossy().into_owned()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The place of `root` with `layers` nested in it.
fn place(root: &str, layers: &[&str]) -> Bytes {
    let mut p = place_under(None, root.as_bytes());
    for l in layers {
        p = place_under(Some(p.as_slice()), l.as_bytes());
    }
    p
}

fn lens(p: &Bytes) -> Lens<'_> {
    Lens {
        place: Some(p.as_slice()),
        add_only: false,
    }
}

fn show(f: Fault) -> (i32, String) {
    (
        f.kind,
        String::from_utf8(f.field.as_slice().to_vec()).unwrap(),
    )
}

fn text(l: Lens<'_>, p: &str) -> Result<String, (i32, String)> {
    read_all(l, p.as_bytes())
        .map(|b| String::from_utf8(b.as_slice().to_vec()).unwrap())
        .map_err(show)
}

fn sample() -> Tree {
    let t = Tree::new("walk");
    t.file("root/a/x", "ax");
    t.file("root/x", "rx");
    t.file("out", "outside");
    t.link("root/in", "a/x");
    t.link("root/up", "../out");
    t.link("root/abs", &t.path("out"));
    t.link("root/a/back", "../x");
    t.link("root/dir", "a");
    // A chain of 41 links.
    for k in 0..41 {
        t.link(&format!("root/c{k}"), &format!("c{}", k + 1));
    }
    t.file("root/c41", "end");
    t
}

#[test]
fn the_walk_keeps_every_path_inside_its_view() {
    let t = sample();
    let p = place(&t.path("root"), &[]);
    let v = lens(&p);
    let ok = |s: &str| Ok(s.to_string());
    assert_eq!(text(v, "x"), ok("rx"));
    assert_eq!(text(v, "/x"), ok("rx"));
    assert_eq!(text(v, "./a/../x"), ok("rx"));
    assert_eq!(text(v, "in"), ok("ax"));
    assert_eq!(text(v, "a/back"), ok("rx"));
    assert_eq!(text(v, "dir/x"), ok("ax"));
    // `..` is physical: through the link `dir` to `a`, then up to the root.
    assert_eq!(text(v, "dir/../x"), ok("rx"));
    assert_eq!(text(v, ".."), Err((DENIED, "..".into())));
    assert_eq!(text(v, "a/../../out"), Err((DENIED, "a/../../out".into())));
    assert_eq!(text(v, "up"), Err((DENIED, "up".into())));
    assert_eq!(text(v, "abs"), Err((DENIED, "abs".into())));
    assert_eq!(text(v, "c0"), Err((FAILED, "too many links".into())));
    assert_eq!(text(v, "c1"), ok("end"));
    assert_eq!(text(v, "nope"), Err((NOT_FOUND, "nope".into())));
    assert_eq!(text(v, "x/y"), Err((NOT_FOUND, "x/y".into())));
    // A nested view's floor: its `..` is `Denied`, though the outer one
    // has room.
    let q = place(&t.path("root"), &["a"]);
    assert_eq!(text(lens(&q), "x"), ok("ax"));
    assert_eq!(text(lens(&q), "../x"), Err((DENIED, "../x".into())));
    assert_eq!(text(lens(&q), "back"), Err((DENIED, "back".into())));
    // A link across layers: `dir` in the outer layer leads to `a`.
    let r = place(&t.path("root"), &["dir"]);
    assert_eq!(text(lens(&r), "x"), ok("ax"));
    // A view made above its parent's root sees nothing.
    let above = place(&t.path("root"), &[".."]);
    assert_eq!(text(lens(&above), "out"), Err((DENIED, "out".into())));
    // The world is the host's.
    let w = Lens {
        place: None,
        add_only: false,
    };
    assert_eq!(text(w, &t.path("root/up")), ok("outside"));
}

/// `agl-interp` `host/fs.rs`'s walk table, its tree and rows as written
/// there: both walks must agree (BK-4).
#[test]
fn the_walk_agrees_with_the_interpreters_table() {
    let t = Tree::new("interp");
    t.file("v/x", "vx");
    t.file("v/a/y", "ay");
    t.file("v/b/z", "bz");
    t.file("out", "out");
    t.link("v/in", "a/y");
    t.link("v/up", "../b/z");
    t.link("v/a/up", "../b/z");
    t.link("v/esc", "../out");
    t.link("v/abs", "/etc/hosts");
    t.link("v/l", "b");
    for k in 0..41 {
        t.link(&format!("v/c{k}"), &format!("c{}", k + 1));
    }
    let v = place(&t.path("v"), &[]);
    let a = place(&t.path("v"), &["a"]);
    let ok = |s: &str| Ok(s.to_string());
    let no = |k: i32, s: &str| Err((k, s.to_string()));
    let table = [
        (&v, "x", ok("vx")),
        (&v, "./a/../x", ok("vx")),
        (&v, "/x", ok("vx")),
        (&v, "../out", no(DENIED, "../out")),
        (&v, "in", ok("ay")),
        (&v, "a/up", ok("bz")),
        (&v, "esc", no(DENIED, "esc")),
        (&v, "abs", no(DENIED, "abs")),
        (&v, "c0", no(FAILED, "too many links")),
        (&v, "l/../x", ok("vx")),
        (&a, "up", no(DENIED, "up")),
        (&a, "y", ok("ay")),
    ];
    for (l, p, want) in table {
        assert_eq!(text(lens(l), p), want, "{p}");
    }
    let above = place(&t.path("v"), &[".."]);
    assert_eq!(text(lens(&above), "out"), no(DENIED, "out"));
    let across = place(&t.path("v"), &["l"]);
    assert_eq!(text(lens(&across), "z"), ok("bz"));
}

#[test]
fn a_root_that_is_no_directory_follows_the_simulated_rules() {
    let t = sample();
    let f = place(&t.path("root/x"), &[]);
    assert_eq!(text(lens(&f), "."), Ok("rx".into()));
    assert_eq!(text(lens(&f), "y"), Err((NOT_FOUND, "y".into())));
    assert_eq!(text(lens(&f), ".."), Err((DENIED, "..".into())));
    let m = place(&t.path("root/missing"), &[]);
    let st = stat(lens(&m), b".").map(|_| ()).map_err(show);
    assert_eq!(st, Err((NOT_FOUND, ".".into())));
    let d = place(&t.path("root"), &[]);
    assert_eq!(
        show(make_dir(lens(&d), b".").unwrap_err()),
        (EXISTS, ".".into())
    );
    assert_eq!(
        show(remove(lens(&d), b".").unwrap_err()),
        (DENIED, ".".into())
    );
    let s = stage(lens(&d), b"", b"z").map(|_| ()).map_err(show);
    assert_eq!(s, Err((FAILED, "is a directory".into())));
}

#[test]
fn errnos_map_to_fixed_errors() {
    let k = |e| show(fault(e, b"p"));
    assert_eq!(k(ENOENT), (NOT_FOUND, "p".into()));
    assert_eq!(k(ENOTDIR), (NOT_FOUND, "p".into()));
    for e in [EACCES, EPERM, EROFS, EINVAL, EBUSY] {
        assert_eq!(k(e), (DENIED, "p".into()));
    }
    assert_eq!(k(EEXIST), (EXISTS, "p".into()));
    assert_eq!(k(EISDIR), (FAILED, "is a directory".into()));
    assert_eq!(k(ELOOP), (FAILED, "too many links".into()));
    assert_eq!(k(105), (FAILED, "host error 105".into()));
}

/// The host's own constants: each flag and errno pinned by what the kernel
/// does with it.
#[test]
fn the_declared_flags_and_errnos_are_the_hosts() {
    let t = Tree::new("flags");
    t.file("f", "abc");
    t.link("l", "f");
    t.link("ld", "d");
    std::fs::create_dir(t.0.join("d")).unwrap();
    std::fs::write(t.0.join("d/k"), "").unwrap();
    let dir = sys_open(AT_FDCWD, t.path("").as_bytes(), dir_flags(), 0).unwrap();
    assert_eq!(
        sys_open(dir.raw(), b"f", dir_flags(), 0).err(),
        Some(ENOTDIR)
    );
    // A link to a directory: `ENOTDIR` (macOS) or `ELOOP` (Linux); either
    // way the walk reads it as a link.
    let e = sys_open(dir.raw(), b"ld", dir_flags(), 0).err();
    assert!(e == Some(ELOOP) || e == Some(ENOTDIR));
    assert_eq!(
        sys_open(dir.raw(), b"l", O_RDONLY | os::O_NOFOLLOW, 0).err(),
        Some(ELOOP)
    );
    assert!(sys_open(dir.raw(), b"d", dir_flags(), 0).is_ok());
    let flags = O_WRONLY | os::O_CREAT | os::O_EXCL | os::O_CLOEXEC;
    assert_eq!(sys_open(dir.raw(), b"f", flags, 0o666).err(), Some(EEXIST));
    assert!(sys_open(dir.raw(), b"g", flags, 0o666).is_ok());
    assert!(t.0.join("g").exists());
    assert_eq!(sys_unlink(dir.raw(), b"d", AT_REMOVEDIR), Err(ENOTEMPTY));
    assert_eq!(sys_unlink(dir.raw(), b"nope", 0), Err(ENOENT));
    assert_eq!(sys_unlink(dir.raw(), b"l", 0), Ok(()));
    assert!(t.0.join("f").exists());
    assert!(sys_statat(dir.raw(), b"l", false).is_err());
    assert_eq!(c_path(b"a\0b").err(), Some(EINVAL));
}

/// `struct stat`'s fields where the declared offsets say, against `std`.
#[test]
fn stat_fields_sit_where_the_layout_says() {
    let t = Tree::new("stat");
    t.file("f", "hello, world");
    let m = std::fs::metadata(t.0.join("f")).unwrap();
    let st = sys_statat(AT_FDCWD, t.path("f").as_bytes(), true).unwrap();
    assert_eq!(st.mode(), m.mode());
    assert_eq!(st.word(os::SIZE_AT), 12);
    assert_eq!(st.word(os::MTIME_AT), m.mtime());
    assert_eq!(st.word(os::MTIME_AT + 8), m.mtime_nsec());
    assert!(!st.is_dir());
    assert!(
        sys_statat(AT_FDCWD, t.path("").as_bytes(), true)
            .unwrap()
            .is_dir()
    );
    let i = stat(lens(&place(&t.path(""), &[])), b"f")
        .map_err(show)
        .ok()
        .unwrap();
    assert_eq!(i.name.as_slice(), b"f");
    assert_eq!(i.modified, m.mtime() * 1_000_000_000 + m.mtime_nsec());
}

/// `list` reads `d_name` where the `struct dirent` layout says, sorted,
/// hiding this process's temporary names, a link's own kind.
#[test]
fn list_gives_the_entries_by_name_from_the_dirent_layout() {
    let t = Tree::new("list");
    t.file("b", "12");
    t.file("a", "1");
    t.file("a-much-longer-name", "");
    std::fs::create_dir(t.0.join("sub")).unwrap();
    t.link("ln", "sub");
    let p = place(&t.path(""), &[]);
    let s = stage(lens(&p), b"c", b"staged").map_err(show).ok().unwrap();
    let ls = list(lens(&p), b".").map_err(show).ok().unwrap();
    let got: Vec<(String, i64, bool)> = ls
        .items
        .as_slice()
        .iter()
        .map(|i| {
            (
                String::from_utf8(ls.name(i).to_vec()).unwrap(),
                i.size,
                i.is_dir,
            )
        })
        .collect();
    let want = [
        ("a", 1, false),
        ("a-much-longer-name", 0, false),
        ("b", 2, false),
        ("ln", ls.items.as_slice().get(3).unwrap().size, false),
        ("sub", 0, true),
    ];
    let want: Vec<(String, i64, bool)> = want
        .iter()
        .map(|(n, s, d)| (n.to_string(), *s, *d))
        .collect();
    assert_eq!(got, want);
    s.publish(b"c").map_err(show).unwrap();
    assert_eq!(std::fs::read_to_string(t.0.join("c")).unwrap(), "staged");
    let nd = list(lens(&p), b"b").map(|_| ()).map_err(show);
    assert_eq!(nd, Err((FAILED, "not a directory".into())));
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_staged_file_is_seen_only_once_published_and_unlinked_when_dropped() {
    let t = Tree::new("stage");
    let p = place(&t.path(""), &[]);
    let s = stage(lens(&p), b"f", b"one").map_err(show).ok().unwrap();
    assert_eq!(names(&t.0).len(), 1);
    assert!(!t.0.join("f").exists());
    drop(s);
    assert!(names(&t.0).is_empty());
    let w = Lens {
        place: None,
        add_only: false,
    };
    let s = stage(w, t.path("g").as_bytes(), b"two")
        .map_err(show)
        .ok()
        .unwrap();
    s.publish(b"g").map_err(show).unwrap();
    assert_eq!(names(&t.0), ["g"]);
}

fn adding(p: &Bytes) -> Lens<'_> {
    Lens {
        add_only: true,
        ..lens(p)
    }
}

/// `agl-interp` `host/fs.rs`'s test of the same name, its rows as written
/// there: both hosts must agree (BK-4).
#[test]
fn an_add_refuses_every_path_where_something_is() {
    let t = sample();
    t.link("root/dangling", "nowhere");
    let add = |l: Lens<'_>, p: &str| stage(l, p.as_bytes(), b"no").map(|_| ()).map_err(show);
    let err = |kind: i32, p: &str| Err((kind, p.to_string()));
    let v = place(&t.path("root"), &[]);
    for p in ["x", "a", "dir", "up", "dangling", ".", "a/.."] {
        assert_eq!(add(adding(&v), p), err(EXISTS, p), "{p}");
    }
    for p in ["../out", "../new"] {
        assert_eq!(add(adding(&v), p), err(DENIED, p), "{p}");
    }
    assert_eq!(add(adding(&v), "no/x"), err(NOT_FOUND, "no/x"));
    let above = place(&t.path("root"), &[".."]);
    assert_eq!(add(adding(&above), "."), err(DENIED, "."));
    // A view whose root is missing still has one.
    let gone = place(&t.path("gone"), &["x"]);
    assert_eq!(add(adding(&gone), "."), err(EXISTS, "."));
    let w = Lens {
        add_only: true,
        ..WORLD
    };
    for p in [
        "root/x",
        "root/dangling",
        "root/dangling/",
        "root/up",
        "root/a/",
    ] {
        let p = t.path(p);
        assert_eq!(add(w, &p), err(EXISTS, &p), "{p}");
    }
    assert_eq!(add(w, &t.path("root/new/")), err(FAILED, "is a directory"));
    assert!(!names(&t.0).iter().any(|n| n == "nowhere"));
    assert!(
        !names(&t.0.join("root"))
            .iter()
            .any(|n| n.starts_with(".agl"))
    );
}

#[test]
fn an_add_is_published_only_where_nothing_is() {
    let t = Tree::new("add");
    let p = place(&t.path(""), &[]);
    let staged =
        |p: &Bytes, name: &[u8]| stage(adding(p), name, b"one").map_err(show).ok().unwrap();
    staged(&p, b"a").publish(b"a").map_err(show).unwrap();
    assert_eq!(text(lens(&p), "a"), Ok("one".into()));
    let late = staged(&p, b"b");
    t.link("b", "nowhere");
    assert_eq!(late.publish(b"b").map_err(show), Err((EXISTS, "b".into())));
    assert_eq!(names(&t.0), ["a", "b"]);
}

#[test]
fn a_file_system_with_no_links_fails_an_add() {
    let unsupported = (FAILED, "hard links are not supported".to_string());
    let kind = |e: i32| show(link_fault(e, b"a"));
    assert_eq!(kind(EPERM), unsupported);
    assert_eq!(kind(os::ENOTSUP), unsupported);
    assert_eq!(kind(os::EOPNOTSUPP), unsupported);
    assert_eq!(kind(EEXIST), (EXISTS, "a".into()));
    assert_eq!(kind(EACCES), (DENIED, "a".into()));
}

#[test]
fn rename_checks_in_the_simulated_order() {
    let t = Tree::new("rename");
    t.file("f", "1");
    t.file("g", "2");
    std::fs::create_dir(t.0.join("d")).unwrap();
    std::fs::create_dir(t.0.join("e")).unwrap();
    let p = place(&t.path(""), &[]);
    let v = lens(&p);
    let r = |a: &str, b: &str| rename(v, a.as_bytes(), b.as_bytes()).map_err(show);
    assert_eq!(r("f", "f/g"), Err((DENIED, "f/g".into())));
    assert_eq!(r("missing", "d"), Err((NOT_FOUND, "missing".into())));
    assert_eq!(r("d", "e"), Err((EXISTS, "e".into())));
    assert_eq!(r("f", "nope/x"), Err((NOT_FOUND, "nope/x".into())));
    assert_eq!(r("f", "."), Err((DENIED, ".".into())));
    assert_eq!(r("f", "g"), Ok(()));
    assert_eq!(std::fs::read_to_string(t.0.join("g")).unwrap(), "1");
    assert_eq!(remove(v, b"d").map_err(show), Ok(()));
    std::fs::write(t.0.join("e/k"), "").unwrap();
    assert_eq!(
        remove(v, b"e").map_err(show),
        Err((FAILED, "directory not empty".into()))
    );
}

const WORLD: Lens<'static> = Lens {
    place: None,
    add_only: false,
};

#[test]
fn the_root_rules_hold_on_the_path_as_written_before_any_lookup() {
    let t = sample();
    let r = |l: Lens<'_>, a: &str, b: &str| rename(l, a.as_bytes(), b.as_bytes()).map_err(show);
    let denied = |p: &str| Err((DENIED, p.to_string()));
    let gone = place(&t.path("gone"), &[]);
    assert_eq!(r(lens(&gone), "x", "."), denied("."));
    let file = place(&t.path("out"), &[]);
    assert_eq!(r(lens(&file), "x", "."), denied("."));
    let v = place(&t.path("root"), &[]);
    assert_eq!(r(lens(&v), "gone/x", "."), denied("."));
    assert_eq!(r(lens(&v), "gone/x", "gone/x/y"), denied("gone/x/y"));
    let nested = place(&t.path("gone"), &["x"]);
    let md = make_dir(lens(&nested), b".").map_err(show);
    assert_eq!(md, Err((EXISTS, ".".into())));
    let st = stage(lens(&nested), b".", b"").map(|_| ()).map_err(show);
    assert_eq!(st, Err((FAILED, "is a directory".into())));
    assert_eq!(remove(lens(&nested), b"a/..").map_err(show), denied("a/.."));
    let deep = place(&t.path("root"), &["gone", "y"]);
    let md = make_dir(lens(&deep), b".").map_err(show);
    assert_eq!(md, Err((EXISTS, ".".into())));
    assert_eq!(r(WORLD, &t.path("nope"), "."), denied("."));
    assert_eq!(r(WORLD, &t.path("root/x"), "a/.."), denied("a/.."));
    assert_eq!(text(lens(&v), "x"), Ok("rx".into()));
}

#[test]
fn the_subtree_rule_resolves_dot_dot_first() {
    let t = sample();
    let p = place(&t.path("root"), &[]);
    let r = |l: Lens<'_>, a: &str, b: &str| rename(l, a.as_bytes(), b.as_bytes()).map_err(show);
    assert_eq!(r(lens(&p), "a", "a/../a2"), Ok(()));
    assert_eq!(text(lens(&p), "a2/x"), Ok("ax".into()));
    let (from, to) = (t.path("root/a2"), t.path("root/a2/../a3"));
    assert_eq!(r(WORLD, &from, &to), Ok(()));
    assert_eq!(text(lens(&p), "a3/x"), Ok("ax".into()));
    assert_eq!(r(lens(&p), "a3", "./a3/b"), Err((DENIED, "./a3/b".into())));
}

#[test]
fn stat_through_a_final_link_names_the_link() {
    let t = sample();
    t.link("root/self", ".");
    let p = place(&t.path("root"), &[]);
    let name = |l: Lens<'_>, s: &str| {
        stat(l, s.as_bytes())
            .map(|i| String::from_utf8(i.name.as_slice().to_vec()).unwrap())
            .map_err(show)
    };
    assert_eq!(name(lens(&p), "dir"), Ok("dir".into()));
    assert_eq!(name(lens(&p), "in"), Ok("in".into()));
    assert_eq!(name(lens(&p), "self"), Ok("self".into()));
    assert_eq!(name(WORLD, &t.path("root/dir")), Ok("dir".into()));
}

#[test]
fn a_world_write_to_a_path_ending_in_a_slash_names_a_directory() {
    let t = sample();
    let w = |s: &str| stage(WORLD, s.as_bytes(), b"X").map(|_| ()).map_err(show);
    let is_dir = Err((FAILED, "is a directory".to_string()));
    assert_eq!(w(&format!("{}/", t.path("root/x"))), is_dir);
    assert_eq!(w(&format!("{}/", t.path("root/new"))), is_dir);
    assert_eq!(text(WORLD, &t.path("root/x")), Ok("rx".into()));
    assert!(!t.0.join("root/new").exists());
}

/// A link target longer than the first buffer `link` tries is read whole.
#[cfg(target_os = "linux")]
#[test]
fn a_long_link_target_is_read_whole() {
    let t = Tree::new("long");
    let target = format!("{}/x", "d".repeat(2000));
    t.link("l", &target);
    let dir = sys_open(
        AT_FDCWD,
        t.path("").as_bytes(),
        O_RDONLY | os::O_DIRECTORY,
        0,
    )
    .unwrap();
    let got = link(dir.raw(), b"l").map_err(show).unwrap().unwrap();
    assert_eq!(got.as_slice(), target.as_bytes());
}

/// An abandoned job's record is dropped when it arrives: its staged file
/// unlinked, its descriptor closed.
#[test]
fn an_abandoned_job_drops_its_result_unlinking_the_temporary_file() {
    let t = Tree::new("abandon");
    let mut p = crate::poll::Poller::new().unwrap();
    let pl = place(&t.path(""), &[]);
    let rec = job(Work::Stage {
        at: At::of(lens(&pl), b"f"),
        data: Bytes::of(b"lost"),
    });
    let j = p.submit(run_job, rec.cast()).unwrap();
    // The job staged its file: given up now, it is dropped when it
    // arrives, or at once when it already did.
    let start = std::time::Instant::now();
    while names(&t.0).is_empty() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "the job never staged its file"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let gone = p.abandon(j, drop_job);
    assert!(gone.is_none(), "no wait has seen it back");
    while !names(&t.0).is_empty() {
        assert!(p.wait(Some(10_000_000_000)));
    }
    assert!(names(&t.0).is_empty());
    assert_eq!(open_fds(&t), 0);
}

/// How many of this process's descriptors refer to a file or directory
/// of `t`, the tree included: by inode, so descriptors other test
/// threads open meanwhile do not count.
fn open_fds(t: &Tree) -> usize {
    let key = |m: &std::fs::Metadata| (m.dev(), m.ino());
    let mut inodes = Vec::new();
    let mut todo = vec![t.0.clone()];
    while let Some(d) = todo.pop() {
        inodes.push(key(&std::fs::metadata(&d).unwrap()));
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else {
                inodes.push(key(&m));
            }
        }
    }
    std::fs::read_dir("/dev/fd")
        .unwrap()
        .flatten()
        // Opening `/dev/fd/N` gives the file descriptor N refers to.
        .filter_map(|e| std::fs::File::open(e.path()).ok()?.metadata().ok())
        .filter(|m| inodes.contains(&key(m)))
        .count()
}

/// No operation keeps a descriptor, failed ones included.
#[test]
fn no_operation_keeps_a_descriptor() {
    let t = sample();
    let p = place(&t.path("root"), &["a"]);
    let q = place(&t.path("root"), &[]);
    assert_eq!(open_fds(&t), 0);
    let held = open(lens(&q), b"x").map_err(show).unwrap();
    assert_eq!(open_fds(&t), 1, "a held descriptor is counted");
    drop(held);
    for _ in 0..3 {
        let _ = text(lens(&q), "dir/../in");
        let _ = text(lens(&q), "c0");
        let _ = text(lens(&p), "../x");
        let _ = stat(lens(&q), b"a");
        let _ = list(lens(&q), b".");
        let _ = list(lens(&q), b"x");
        let _ = make_dir(lens(&q), b"m");
        let _ = remove(lens(&q), b"m");
        let _ = rename(lens(&q), b"x", b"y");
        let _ = rename(lens(&q), b"y", b"x");
        let _ = stage(lens(&q), b"s", b"1").map(|s| s.publish(b"s"));
        let _ = open(lens(&q), b"x");
    }
    assert_eq!(open_fds(&t), 0);
}
