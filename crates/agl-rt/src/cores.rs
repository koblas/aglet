//! How many cores the process may use (design 997, choice 8): those it may run
//! on, and on Linux no more than its CPU quota pays for. A quota stands in the
//! files of the process's control group and of each group above it, and the
//! least one holds. What cannot be read, or says something else than a quota,
//! is none.

use crate::par::MOST;

/// The cores that `online` cores and a quota of `paid` leave the process, from
/// 1 to as many as a program may have workers.
fn usable_of(online: usize, paid: Option<usize>) -> usize {
    online.min(paid.unwrap_or(usize::MAX)).clamp(1, MOST)
}

/// The number that `text` holds, with white space around it.
fn number(text: &[u8]) -> Option<u64> {
    core::str::from_utf8(text).ok()?.trim().parse().ok()
}

/// How many cores `quota` microseconds of each `period` are, rounded up.
fn cores(quota: u64, period: u64) -> Option<usize> {
    if period == 0 {
        return None;
    }
    usize::try_from(quota.div_ceil(period)).ok()
}

/// The cores that a `cpu.max` pays for (control groups version 2): the quota,
/// or `max` for none, and the period.
fn paid_v2(text: &[u8]) -> Option<usize> {
    let mut words = text
        .split(u8::is_ascii_whitespace)
        .filter(|w| !w.is_empty());
    cores(number(words.next()?)?, number(words.next()?)?)
}

/// The path in a line of `/proc/self/cgroup`, `<id>:<controllers>:<path>`, and
/// whether it is of version 2 (no controllers); `None` for a line of version 1
/// of which the CPU is no controller.
fn group(line: &[u8]) -> Option<(&[u8], bool)> {
    let mut parts = line.splitn(3, |b| *b == b':');
    let (_, controllers, path) = (parts.next()?, parts.next()?, parts.next()?);
    let v2 = controllers.is_empty();
    let cpu = controllers.split(|b| *b == b',').any(|c| c == b"cpu");
    (v2 || cpu).then_some((path, v2))
}

/// A path of at most 1,023 bytes, with a NUL after it. What is longer is cut,
/// and names no file.
struct Name([u8; 1024], usize);

impl Name {
    fn of(parts: &[&[u8]]) -> Name {
        let mut name = Name([0; 1024], 0);
        for b in parts.iter().copied().flatten() {
            if name.1 + 1 < name.0.len()
                && let Some(at) = name.0.get_mut(name.1)
            {
                *at = *b;
                name.1 += 1;
            }
        }
        name
    }

    /// The path, with the NUL.
    fn bytes(&self) -> &[u8] {
        self.0.get(..=self.1).unwrap_or_default()
    }
}

/// The least cores that the quotas of the process's groups pay for, `None` for
/// no quota. `read` gives the start of a file, as much as the buffer holds, and
/// how long that is, or `None` for one it cannot read.
///
/// The groups are looked up where every distribution mounts them. In a
/// container the path may be the host's, which is not there, and then the
/// mount's own group is the container's: that is the last one asked.
fn paid(mut read: impl FnMut(&Name, &mut [u8]) -> Option<usize>) -> Option<usize> {
    // Its lines are few and short. A task's stack holds this, and the guard
    // below that is larger still.
    let mut groups = [0; 4096];
    let n = read(&Name::of(&[b"/proc/self/cgroup"]), &mut groups)?;
    let mut least: Option<usize> = None;
    let mut number_in = |parts: &[&[u8]], how: fn(&[u8]) -> Option<usize>| {
        let mut text = [0; 64];
        let n = read(&Name::of(parts), &mut text)?;
        how(text.get(..n)?)
    };
    for line in groups.get(..n)?.split(|b| *b == b'\n') {
        let Some((mut path, v2)) = group(line) else {
            continue;
        };
        loop {
            path = path.strip_suffix(b"/").unwrap_or(path);
            let got = if v2 {
                number_in(&[b"/sys/fs/cgroup", path, b"/cpu.max"], paid_v2)
            } else {
                // -1 for no quota, which is no `u64`.
                let mut one = |file: &[u8]| {
                    number_in(&[b"/sys/fs/cgroup/cpu", path, file], |t| {
                        usize::try_from(number(t)?).ok()
                    })
                };
                one(b"/cpu.cfs_quota_us")
                    .zip(one(b"/cpu.cfs_period_us"))
                    .and_then(|(quota, period)| cores(quota as u64, period as u64))
            };
            least = [least, got].into_iter().flatten().min();
            let Some(up) = path.iter().rposition(|b| *b == b'/') else {
                break;
            };
            path = path.get(..up).unwrap_or_default();
        }
    }
    least
}

/// How many cores the process may use now.
#[cfg(target_os = "macos")]
pub(crate) fn usable() -> usize {
    usable_of(online(), None)
}

/// How many cores the process may use now.
#[cfg(not(target_os = "macos"))]
pub(crate) fn usable() -> usize {
    usable_of(
        host::allowed().unwrap_or_else(online),
        paid(host::read_file),
    )
}

/// The cores that are online.
fn online() -> usize {
    unsafe extern "C" {
        fn sysconf(name: i32) -> isize;
    }
    // `_SC_NPROCESSORS_ONLN`.
    let name = if cfg!(target_os = "macos") { 58 } else { 84 };
    // SAFETY: libc `sysconf`.
    usize::try_from(unsafe { sysconf(name) }).unwrap_or(1)
}

/// What Linux says.
#[cfg(not(target_os = "macos"))]
mod host {
    use super::Name;

    // reason: as in `poll.rs`, `*mut u8` for `void *`.
    #[allow(suspicious_runtime_symbol_definitions)]
    unsafe extern "C" {
        fn sched_getaffinity(pid: i32, size: usize, mask: *mut u64) -> i32;
        fn openat(dir: i32, path: *const u8, flags: i32, ...) -> i32;
        fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
        fn close(fd: i32) -> i32;
    }

    /// How many cores the calling thread may run on. `None` where the host does
    /// not say, or has more than 8,192.
    pub(super) fn allowed() -> Option<usize> {
        let mut mask = [0u64; 128];
        // SAFETY: a mask of the size given; 0 is the calling thread.
        let rc = unsafe { sched_getaffinity(0, size_of_val(&mask), mask.as_mut_ptr()) };
        let n: u32 = mask.iter().map(|m| m.count_ones()).sum();
        (rc == 0 && n > 0).then_some(n as usize)
    }

    /// Fills `buf` with the start of the file at `name`: how many bytes.
    pub(super) fn read_file(name: &Name, buf: &mut [u8]) -> Option<usize> {
        /// `O_RDONLY | O_CLOEXEC`.
        const FLAGS: i32 = 0x8_0000;
        // SAFETY: a path from the root, with a NUL after it.
        let fd = unsafe { openat(-1, name.bytes().as_ptr(), FLAGS) };
        if fd < 0 {
            return None;
        }
        let mut n = 0;
        while let Some(rest) = buf.get_mut(n..).filter(|r| !r.is_empty()) {
            // SAFETY: an open descriptor, and room for as many bytes.
            let got = unsafe { read(fd, rest.as_mut_ptr(), rest.len()) };
            match usize::try_from(got) {
                Ok(0) | Err(_) => break,
                Ok(got) => n += got,
            }
        }
        // SAFETY: opened above.
        unsafe { close(fd) };
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quota_is_rounded_up_to_whole_cores() {
        for (text, n) in [
            ("max 100000\n", None),
            ("200000 100000\n", Some(2)),
            ("150000 100000\n", Some(2)),
            ("1000 100000\n", Some(1)),
            ("400000 100000", Some(4)),
            ("100000 0\n", None),
            ("100000\n", None),
            ("-1 100000\n", None),
            ("lots 100000\n", None),
            ("99999999999999999999 100000\n", None),
            ("", None),
            ("\u{ff}\n", None),
        ] {
            assert_eq!(paid_v2(text.as_bytes()), n, "{text:?}");
        }
    }

    #[test]
    fn there_is_one_core_at_least_and_256_at_most() {
        assert_eq!(usable_of(0, None), 1);
        assert_eq!(usable_of(8, None), 8);
        assert_eq!(usable_of(8, Some(0)), 1);
        assert_eq!(usable_of(8, Some(3)), 3);
        assert_eq!(usable_of(2, Some(3)), 2);
        assert_eq!(usable_of(256, None), 256);
        assert_eq!(usable_of(257, None), 256);
        assert_eq!(usable_of(1000, Some(300)), 256);
    }

    #[test]
    fn a_line_names_a_group_of_version_2_or_of_the_cpu() {
        for (line, got) in [
            ("0::/user.slice", Some(("/user.slice", true))),
            ("0::/", Some(("/", true))),
            ("4:cpu,cpuacct:/a:b", Some(("/a:b", false))),
            ("4:cpuacct,cpu:/a", Some(("/a", false))),
            ("5:cpuset:/a", None),
            ("1:name=systemd:/a", None),
            ("0:", None),
            ("", None),
        ] {
            let got = got.map(|(path, v2)| (path.as_bytes(), v2));
            assert_eq!(group(line.as_bytes()), got, "{line:?}");
        }
    }

    /// What [`paid`] makes of a host with `files`, and which it asked for.
    fn on(files: &[(&str, &str)]) -> (Option<usize>, Vec<String>) {
        let mut asked = Vec::new();
        let got = paid(|name, buf| {
            let name =
                core::ffi::CStr::from_bytes_with_nul(name.bytes()).expect("a NUL at its end");
            let name = name.to_str().unwrap().to_string();
            let text = files.iter().find(|(f, _)| *f == name).map(|(_, t)| *t);
            asked.push(name);
            let n = text?.len().min(buf.len());
            buf[..n].copy_from_slice(&text?.as_bytes()[..n]);
            Some(n)
        });
        (got, asked)
    }

    const GROUPS: &str = "/proc/self/cgroup";

    #[test]
    fn the_least_quota_of_a_group_and_those_above_it_holds() {
        let (got, asked) = on(&[
            (GROUPS, "0::/pods/one\n"),
            ("/sys/fs/cgroup/pods/one/cpu.max", "max 100000\n"),
            ("/sys/fs/cgroup/pods/cpu.max", "300000 100000\n"),
        ]);
        assert_eq!(got, Some(3));
        let files = ["/pods/one/cpu.max", "/pods/cpu.max", "/cpu.max"];
        let files = files.map(|f| format!("/sys/fs/cgroup{f}"));
        assert_eq!(asked[1..], files);

        let (got, _) = on(&[
            (GROUPS, "0::/pods/one\n"),
            ("/sys/fs/cgroup/pods/one/cpu.max", "120000 100000\n"),
            ("/sys/fs/cgroup/pods/cpu.max", "300000 100000\n"),
        ]);
        assert_eq!(got, Some(2));
    }

    /// The path is the host's, or `/` where the container has a name space of
    /// its own.
    #[test]
    fn in_a_container_the_quota_is_at_the_mount() {
        for path in ["/docker/0123", "/"] {
            let (got, _) = on(&[
                (GROUPS, &format!("0::{path}\n")),
                ("/sys/fs/cgroup/cpu.max", "50000 100000\n"),
            ]);
            assert_eq!(got, Some(1), "{path}");
        }
    }

    #[test]
    fn version_1_has_the_quota_and_the_period_in_a_file_each() {
        let groups = "9:cpuset:/a\n4:cpu,cpuacct:/a\n0::/a\n";
        let quota = |text| {
            on(&[
                (GROUPS, groups),
                ("/sys/fs/cgroup/cpu/a/cpu.cfs_quota_us", text),
                ("/sys/fs/cgroup/cpu/a/cpu.cfs_period_us", "100000\n"),
            ])
            .0
        };
        assert_eq!(quota("250000\n"), Some(3));
        assert_eq!(quota("-1\n"), None);
        let no_period = [
            (GROUPS, groups),
            ("/sys/fs/cgroup/cpu/a/cpu.cfs_quota_us", "250000\n"),
        ];
        assert_eq!(on(&no_period).0, None);
    }

    #[test]
    fn no_file_or_a_path_too_long_is_no_quota() {
        assert_eq!(on(&[]).0, None);
        assert_eq!(on(&[(GROUPS, "0::/a\n")]).0, None);
        let long = format!("0::/{}\n", "a".repeat(3000));
        assert_eq!(on(&[(GROUPS, &long)]).0, None);
        let cut = format!("0::/{}\n", "a".repeat(9000));
        assert_eq!(on(&[(GROUPS, &cut)]).0, None);
    }

    /// `std` rounds a quota down.
    #[test]
    fn this_machine_has_as_many_cores_as_std_says() {
        let std = std::thread::available_parallelism().map_or(1, usize::from);
        assert!((std..=std + 1).contains(&usable()), "{std}, {}", usable());
    }
}
