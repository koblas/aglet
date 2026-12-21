//! The simulated world's scripted state (design 866 part 2), as `agl
//! test`'s world keeps it (`agl-interp` `natives/sys.rs`): the printed
//! lines and log lines a test build keeps instead of writing them
//! (BK-104), the scripted standard input every simulated build reads,
//! empty unless `std.testing` filled it (BK-105), the environment and the
//! platform. The scheduler runs on one thread, so nothing here is locked.

use crate::grow::Grow;

/// Byte strings kept end to end in one buffer.
pub(crate) struct Lines {
    text: Grow<u8>,
    ends: Grow<usize>,
}

impl Lines {
    const fn new() -> Self {
        Lines {
            text: Grow::new(),
            ends: Grow::new(),
        }
    }

    fn push(&mut self, b: &[u8]) {
        self.text.extend(b);
        self.ends.push(self.text.len());
    }

    fn len(&self) -> usize {
        self.ends.len()
    }

    /// The `i`th string.
    fn get(&self, i: usize) -> Option<&[u8]> {
        let ends = self.ends.as_slice();
        let from = match i.checked_sub(1) {
            Some(p) => *ends.get(p)?,
            None => 0,
        };
        self.text.as_slice().get(from..*ends.get(i)?)
    }
}

/// What a simulated `Console.read_line` takes from the script.
#[derive(Debug, PartialEq)]
enum Next<'a> {
    Line(&'a [u8]),
    /// A scripted failure, its reason verbatim (AR-76).
    Failure(&'a [u8]),
    End,
}

/// The scripted world.
struct Script {
    printed: Lines,
    log: Lines,
    stdin: Lines,
    /// Whether each `stdin` entry is a failure's reason, not a line.
    failure: Grow<bool>,
    /// How many `stdin` entries were taken.
    taken: usize,
    /// Names and values, alternating; the later of two names wins.
    env: Lines,
    /// The `env.Os` and `env.Arch` codes `testing.platform` set.
    platform: Option<(i32, i32)>,
}

impl Script {
    const fn new() -> Self {
        Script {
            printed: Lines::new(),
            log: Lines::new(),
            stdin: Lines::new(),
            failure: Grow::new(),
            taken: 0,
            env: Lines::new(),
            platform: None,
        }
    }

    fn script_stdin(&mut self, entry: &[u8], failure: bool) {
        self.stdin.push(entry);
        self.failure.push(failure);
    }

    /// Takes the front entry of the scripted standard input.
    fn read_line(&mut self) -> Next<'_> {
        let i = self.taken;
        let (Some(b), Some(f)) = (self.stdin.get(i), self.failure.as_slice().get(i)) else {
            return Next::End;
        };
        self.taken += 1;
        if *f { Next::Failure(b) } else { Next::Line(b) }
    }

    fn set_env(&mut self, name: &[u8], value: &[u8]) {
        self.env.push(name);
        self.env.push(value);
    }

    /// The value `testing.env` last gave `name`.
    fn env(&self, name: &[u8]) -> Option<&[u8]> {
        (0..self.env.len() / 2)
            .rev()
            .find(|k| self.env.get(2 * k) == Some(name))
            .and_then(|k| self.env.get(2 * k + 1))
    }
}

#[cfg(not(test))]
pub(crate) mod entry {
    use super::{Lines, Next, Script};
    use crate::Str;
    use crate::list;
    use crate::sys::{alloc, bytes};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, Ordering};

    static SCRIPT: AtomicPtr<Script> = AtomicPtr::new(null_mut());

    /// The world's script, made on first use and never freed.
    fn script<'a>() -> &'a mut Script {
        let mut s = SCRIPT.load(Ordering::Relaxed);
        if s.is_null() {
            s = alloc(core::mem::size_of::<Script>()).cast();
            // SAFETY: a fresh block the size of a `Script`.
            unsafe { s.write(Script::new()) };
            SCRIPT.store(s, Ordering::Relaxed);
        }
        // SAFETY: made above or before; the worker alone uses it, and no
        // reference is held across a switch.
        unsafe { &mut *s }
    }

    /// Keeps a printed line, without its newline (BK-104).
    pub(crate) fn keep_printed(line: &[u8]) {
        script().printed.push(line);
    }

    /// Keeps a log line, without its newline (BK-104).
    pub(crate) fn keep_log(line: &[u8]) {
        script().log.push(line);
    }

    /// The value `testing.env` gave `name`, a new string in `out`.
    pub(crate) fn env(name: &[u8], out: *mut Str) -> bool {
        match script().env(name) {
            Some(v) => {
                crate::str_of(out, v);
                true
            }
            None => false,
        }
    }

    /// The codes `testing.platform` set, if it did.
    pub(crate) fn platform() -> Option<(i32, i32)> {
        script().platform
    }

    /// A new `List<String>` of `lines`.
    fn list_of(lines: &Lines) -> *mut u8 {
        let es = core::mem::size_of::<Str>();
        let n = lines.len();
        let l = list::new(n, es);
        for i in 0..n {
            let at = list::at(l, es, i).cast::<Str>();
            crate::str_of(at, lines.get(i).unwrap_or_default());
        }
        list::set_len(l, n);
        l
    }

    /// `Console.read_line` under the simulated `Io`, after its io point:
    /// 0 with the scripted line written to `out` as a new string, 5 with a
    /// scripted failure's reason there instead, 3 at the end of the
    /// script (BK-105).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_sim_read_line(out: *mut Str) -> i32 {
        crate::sys::put_str(out, core::ptr::null(), 0);
        let (code, b) = match script().read_line() {
            Next::Line(b) => (0, b),
            Next::Failure(b) => (5, b),
            Next::End => return 3,
        };
        crate::str_of(out, b);
        code
    }

    /// `testing.stdin`: queues each string of the `List<String>` `lines`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_stdin(lines: *mut u8) {
        let es = core::mem::size_of::<Str>();
        let s = script();
        for i in 0..list::len(lines) {
            let l = bytes(list::at(lines, es, i).cast::<Str>());
            s.script_stdin(l, false);
        }
    }

    /// `testing.stdin_failure`: queues a failed read carrying `reason`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_stdin_failure(reason: *const Str) {
        script().script_stdin(bytes(reason), true);
    }

    /// `testing.env`: sets `name` to `value` in the simulated environment.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_env(name: *const Str, value: *const Str) {
        script().set_env(bytes(name), bytes(value));
    }

    /// `testing.platform`: the `env.Os` and `env.Arch` codes `Env.platform`
    /// gives from now on, in `cap.rs`'s `platform_codes` order.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_platform(os: i32, arch: i32) {
        script().platform = Some((os, arch));
    }

    /// `testing.printed`: a new `List<String>` of the printed lines.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_printed() -> *mut u8 {
        list_of(&script().printed)
    }

    /// `testing.log_lines`: a new `List<String>` of the log lines.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_log_lines() -> *mut u8 {
        list_of(&script().log)
    }

    /// `testing.file` at `site`: puts `content` at `path` (SM-9); a path
    /// it cannot put ends the test as `t.fail` does.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_file(site: i32, path: *const Str, content: *const Str) {
        let p = bytes(path);
        if let Err(why) = crate::sim::fs::entry::put_file(p, bytes(content)) {
            crate::testing::end_fail(site, &[b"testing.file: `", p, b"` ", why]);
        }
    }

    /// `testing.advance` by `span` nanoseconds, not negative: moves the
    /// clock, and nothing else; false past `Instant`'s range.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_testing_advance(span: i64) -> bool {
        crate::cap::advance(span)
    }
}

#[cfg(test)]
mod tests {
    use super::{Lines, Next, Script};

    #[test]
    fn lines_keep_each_string_whole() {
        let mut l = Lines::new();
        l.push(b"ab");
        l.push(b"");
        l.push(&[b'x'; 600]);
        assert_eq!(l.len(), 3);
        assert_eq!(l.get(0), Some(&b"ab"[..]));
        assert_eq!(l.get(1), Some(&b""[..]));
        assert_eq!(l.get(2).map(<[u8]>::len), Some(600));
        assert_eq!(l.get(3), None);
    }

    #[test]
    fn scripted_stdin_is_read_in_order_then_ends() {
        let mut s = Script::new();
        assert_eq!(s.read_line(), Next::End);
        s.script_stdin(b"a", false);
        s.script_stdin(b"", true);
        s.script_stdin(b"b", false);
        assert_eq!(s.read_line(), Next::Line(b"a"));
        assert_eq!(s.read_line(), Next::Failure(b""));
        assert_eq!(s.read_line(), Next::Line(b"b"));
        assert_eq!(s.read_line(), Next::End);
        assert_eq!(s.read_line(), Next::End);
    }

    #[test]
    fn the_last_scripted_value_of_a_name_wins() {
        let mut s = Script::new();
        assert_eq!(s.env(b"K"), None);
        s.set_env(b"K", b"v");
        s.set_env(b"", b"x");
        s.set_env(b"K", b"w");
        assert_eq!(s.env(b"K"), Some(&b"w"[..]));
        assert_eq!(s.env(b""), Some(&b"x"[..]));
        assert_eq!(s.env(b"v"), None);
    }
}
