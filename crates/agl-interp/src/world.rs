//! The simulated world a test's `Io` reaches (DOC-SPEC 8 "Simulation and
//! the real world", 12, 15 "Interpreter"; design note 037): a virtual
//! clock with the scope tree, an in-memory file system, scripted hosts,
//! environment and console, log lines and a SplitMix64 generator. Each
//! test gets a fresh one, so no test sees another's.
//!
//! `agl run` gives `main` the real world instead (design 586): the same
//! state with [`World::real`] set, whose clock follows the host's and
//! whose `Rand` reads the operating system's entropy.

use crate::slots::Slots;
use crate::value::{Kind, ResId, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

/// How many foreign resource handles have been dropped in the process: a
/// hint, so the eager walk looks for a dead one only after one may have
/// died (design 275). Runs elsewhere only make it look in vain.
pub(crate) static FOREIGN_DROPS: AtomicUsize = AtomicUsize::new(0);

/// The least [`World::given`] holds before it is looked through.
const GIVEN_ROOM: usize = 64;

/// Nanoseconds from 1970-01-01T00:00:00Z to the virtual clock's start,
/// 2000-01-01T00:00:00Z (decision SM-3).
pub(crate) const EPOCH: i128 = 946_684_800 * NS_PER_SEC;
pub(crate) const NS_PER_SEC: i128 = 1_000_000_000;

/// SplitMix64 (DOC-SPEC 12), so results match across implementations:
/// the simulated `Rand`, a `rand.Secure` over it, and `rand.Seeded`, whose
/// value is the generator's state (design 040).
#[derive(Clone, Debug)]
pub(crate) struct SplitMix64(u64);

impl SplitMix64 {
    pub(crate) fn new(seed: u64) -> Self {
        SplitMix64(seed)
    }

    /// The state: seeding a generator with it continues this stream.
    pub(crate) fn state(&self) -> u64 {
        self.0
    }
}

impl Draw for SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// The `Rand` a world draws from: SplitMix64 under simulation, the
/// operating system's entropy under the real `Io` (decision AR-25).
#[derive(Debug)]
pub(crate) enum Rand {
    Sim(SplitMix64),
    // Boxed, so `World` keeps its size: a test's world counts against
    // its heap limit, and a larger one moves where the limit trips
    // (`test/1032-trace-heap-errors`).
    Host(Box<crate::host::Entropy>),
}

impl Rand {
    /// Why the host source stopped giving entropy, once, after a draw
    /// that read none (decision AR-26): the draw's value is not to be
    /// used. Always `None` under simulation.
    pub(crate) fn failure(&mut self) -> Option<String> {
        match self {
            Rand::Sim(_) => None,
            Rand::Host(h) => h.failure(),
        }
    }
}

impl Draw for Rand {
    fn next(&mut self) -> u64 {
        match self {
            Rand::Sim(g) => g.next(),
            Rand::Host(h) => h.next(),
        }
    }
}

/// A source of 64-bit outputs and how every draw maps them to values
/// (DOC-SPEC 12, decisions SM-4, RN-3, RN-4), shared by every source so
/// the mapping is the same whichever one a draw reads.
pub(crate) trait Draw {
    /// The next output.
    fn next(&mut self) -> u64;

    /// An integer in `low..=high` (decision SM-4): the next output modulo
    /// the span. `None` when `low > high`.
    fn int(&mut self, low: i128, high: i128) -> Option<i128> {
        if low > high {
            return None;
        }
        // Unbiased by rejection (decision SM-4): an output at or above the
        // largest multiple of the span below 2^64 is drawn again.
        let span = u128::try_from(high - low).ok()? + 1;
        let zone = (1u128 << 64) - (1u128 << 64) % span;
        let x = loop {
            let x = u128::from(self.next());
            if x < zone {
                break x;
            }
        };
        Some(low + i128::try_from(x % span).ok()?)
    }

    /// A float in `0.0..1.0`: the top 53 bits of the next output.
    fn float(&mut self) -> f64 {
        #[allow(clippy::cast_precision_loss)]
        let top = (self.next() >> 11) as f64;
        top * (1.0 / 9_007_199_254_740_992.0)
    }

    /// A `Bool`: `int(0, 1) == 1`, the low bit of one output (decision
    /// RN-3).
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// An index below `len`, drawn as `int(0, len - 1)`; `None`, with no
    /// draw, when `len` is 0 (decision RN-4).
    fn index(&mut self, len: usize) -> Option<usize> {
        let last = i128::try_from(len.checked_sub(1)?).ok()?;
        self.int(0, last).and_then(|n| usize::try_from(n).ok())
    }

    /// Fisher–Yates from the end: each `i` from `len - 1` down to 1 swaps
    /// with `int(0, i)` (decision RN-4).
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            if let Some(j) = self.index(i + 1) {
                items.swap(i, j);
            }
        }
    }

    /// `count` bytes: successive outputs, little-endian.
    fn bytes(&mut self, count: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            let word = self.next().to_le_bytes();
            let take = (count - out.len()).min(8);
            out.extend_from_slice(word.get(..take).unwrap_or(&[]));
        }
        out
    }
}

/// A scope of the tree (DOC-SPEC 11): the test's at index 0, and one per
/// `within`, `isolate`, `shielded`, group and task.
#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub(crate) parent: Option<u32>,
    /// Virtual nanoseconds; never later than the parent's, except under a
    /// shield.
    pub(crate) deadline: Option<i128>,
    pub(crate) cancelled: bool,
    /// A `shielded` scope: the cancellation and deadlines above it do not
    /// reach it or its descendants (DOC-SPEC 11).
    pub(crate) shield: bool,
}

/// One slot of `World::res`: the resource, `None` once finished, closed
/// or released, or while a call holds it; and a `Weak` of the handle the
/// program holds, so a slot nobody holds is seen (design 048).
#[derive(Debug)]
pub(crate) struct ResSlot {
    pub(crate) res: Option<crate::natives::stream::Res>,
    pub(crate) handle: std::sync::Weak<crate::value::ResId>,
}

/// A stand-in `testing.stand_in` registered: the replacement, and whether
/// it takes the test's `Io` before the target's parameters (ruling #349).
#[derive(Clone, Debug)]
pub(crate) struct StandIn {
    pub(crate) with: Value,
    pub(crate) io: bool,
}

/// What answers at a host and port: a raw listener or an `http.serve`,
/// and the channel of its backlog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Listening {
    pub(crate) chan: u32,
    pub(crate) http: bool,
}

/// One entry of the simulated standard input, queued in call order by
/// `testing.stdin` and `testing.stdin_failure` (decision AR-75): a line
/// one read gives, or a failure one read reports with this reason.
#[derive(Debug)]
pub(crate) enum Scripted {
    Line(String),
    Failure(String),
}

/// A node of the file system.
#[derive(Clone, Debug)]
pub(crate) enum Node {
    File { data: Arc<[u8]>, modified: i128 },
    Dir { modified: i128 },
}

/// What a second world from `t.simulated(seed: n)` has of its own
/// (DOC-SPEC 11; decision TS-R1): its file system, hosts and listeners,
/// environment and platform, console, log, scripted programs,
/// stand-ins and `Rand`. The clock, the scopes, the resources and the
/// scheduler are the test's.
#[derive(Debug, Default)]
pub(crate) struct Side {
    files: BTreeMap<String, Node>,
    env: BTreeMap<String, String>,
    platform: Option<Value>,
    stdin: VecDeque<Scripted>,
    printed: Vec<String>,
    log: Vec<String>,
    programs: BTreeMap<String, Value>,
    hosts: BTreeMap<String, Value>,
    stand_ins: BTreeMap<u32, StandIn>,
    rand: Option<Rand>,
    listeners: BTreeMap<(String, u16), Listening>,
    handle: Weak<SideId>,
}

/// The number of a second world: its place in [`World::others`].
#[derive(Debug)]
struct SideId(u32);

impl Drop for SideId {
    fn drop(&mut self) {
        crate::sched::HANDLE_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Which world a capability, a file writer or a listener acts on: the
/// test's (the default), or a second one, which lives as long as one of
/// these names it.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorldRef(Option<Arc<SideId>>);

impl WorldRef {
    fn id(&self) -> Option<u32> {
        self.0.as_ref().map(|s| s.0)
    }

    /// Whether it is the same world as `other`.
    pub(crate) fn is(&self, other: &WorldRef) -> bool {
        self.id() == other.id()
    }

    /// Whether it is the test's own world.
    pub(crate) fn is_test(&self) -> bool {
        self.0.is_none()
    }
}

#[derive(Debug)]
pub(crate) struct World {
    /// Virtual nanoseconds since 1970 (the instant's representation).
    pub(crate) now: i128,
    pub(crate) start: i128,
    /// The scopes something still runs in: each goes with the body or the
    /// record it was made for.
    pub(crate) scopes: Slots<Scope>,
    pub(crate) files: BTreeMap<String, Node>,
    pub(crate) env: BTreeMap<String, String>,
    /// The `env.Platform` a test set; Linux on X64 when none.
    pub(crate) platform: Option<Value>,
    pub(crate) stdin: VecDeque<Scripted>,
    pub(crate) printed: Vec<String>,
    pub(crate) log: Vec<String>,
    /// The programs `testing.program` scripted, by name, with their
    /// handlers (decision SM-8).
    pub(crate) programs: BTreeMap<String, Value>,
    /// The hosts `testing.host` scripted, by lower-case name, with their
    /// handlers (design 047).
    pub(crate) hosts: BTreeMap<String, Value>,
    /// The stand-in `testing.stand_in` registered for each foreign
    /// function, by its id (decisions SI-1 to SI-3).
    pub(crate) stand_ins: BTreeMap<u32, StandIn>,
    /// The second worlds `t.simulated` made that something still names;
    /// while one is [`World::current`], its state and the test's have
    /// traded places (DOC-SPEC 11; decision TS-R1).
    pub(crate) others: Slots<Side>,
    /// The world whose state the per-world fields hold now.
    pub(crate) current: WorldRef,
    /// Whether the running test is an integration test, whose foreign
    /// calls run compiled and so are not built here (decision SI-5).
    pub(crate) integration: bool,
    /// The running test function, whose constants a `t.forall` draws;
    /// `None` in a contract or law test.
    pub(crate) test: Option<agl_ir::FuncId>,
    pub(crate) rand: Rand,
    /// The seed of the `Map`s and `Set`s made now (design 962): one for the
    /// whole test or program, whichever of its worlds is current.
    pub(crate) table_seed: u64,
    /// The stream readers, writers and memory sources, connections and
    /// listeners made so far, by the index a `Value::Res` holds (designs
    /// 044 and 048).
    pub(crate) res: Slots<ResSlot>,
    /// The indexes of the slots of `res` that may still need the release
    /// walk, in allocation order: each slot that holds a resource or whose
    /// handle is held. Once both are gone the slot goes, so the walk
    /// costs what is live, not what was ever made (#223).
    pub(crate) live_res: Vec<u32>,
    /// The foreign slots of `res` neither released nor given away to a
    /// stand-in (design 275). Only the eager walk frees them, never
    /// [`World::sweep`]; while it is empty, each point of that walk costs
    /// one compare.
    pub(crate) live_foreign: BTreeSet<u32>,
    /// The foreign slots given away and not given back: while there is
    /// none, a stand-in's result is not searched for one.
    pub(crate) given: BTreeSet<u32>,
    /// How many `given` holds before those no handle reaches are let go.
    given_room: usize,
    /// [`FOREIGN_DROPS`] when the eager walk last looked.
    foreign_seen: usize,
    /// The open listeners and `http.serve` endpoints, by lower-case host
    /// and port: the channel of each one's backlog (design 048).
    pub(crate) listeners: BTreeMap<(String, u16), Listening>,
    /// The tasks, groups, channels and cells, and the scheduler's
    /// generator (design 045).
    pub(crate) sched: crate::sched::Sched,
    /// The generator stream `t.forall` draws from, seeded as `split`
    /// seeds a child of the test's seed (design
    /// `037-doc-examples-and-forall.md`).
    pub(crate) forall: SplitMix64,
    /// Whether a `t.forall` of the test failed, so its report names its
    /// seed even at seed 0.
    pub(crate) forall_failed: bool,
    /// Set under the real `Io` of `agl run` (design 586): the host clock
    /// the virtual one follows. The natives that reach the host branch
    /// on it.
    pub(crate) real: Option<crate::host::Wall>,
    /// Under the real `Io`, the poller and standard input, made when a
    /// task first waits on the host (design 844).
    pub(crate) host: Option<Box<crate::host::Host>>,
    /// Set while a program's `main` runs, with the real `Io` or a
    /// simulated one (design 715), rather than a test.
    pub(crate) main: bool,
}

impl Default for World {
    fn default() -> Self {
        World::new(0)
    }
}

impl World {
    pub(crate) fn new(seed: u64) -> Self {
        let mut files = BTreeMap::new();
        files.insert(String::new(), Node::Dir { modified: EPOCH });
        let mut scopes = Slots::new();
        scopes.push(Scope {
            parent: None,
            deadline: None,
            cancelled: false,
            shield: false,
        });
        World {
            now: EPOCH,
            start: EPOCH,
            scopes,
            files,
            env: BTreeMap::new(),
            platform: None,
            stdin: VecDeque::new(),
            printed: Vec::new(),
            log: Vec::new(),
            programs: BTreeMap::new(),
            hosts: BTreeMap::new(),
            stand_ins: BTreeMap::new(),
            others: Slots::new(),
            current: WorldRef::default(),
            integration: false,
            test: None,
            rand: Rand::Sim(SplitMix64::new(seed)),
            table_seed: crate::hash::sim_seed(seed),
            res: Slots::new(),
            live_res: Vec::new(),
            live_foreign: BTreeSet::new(),
            given: BTreeSet::new(),
            given_room: GIVEN_ROOM,
            foreign_seen: 0,
            listeners: BTreeMap::new(),
            sched: crate::sched::Sched::new(seed),
            forall: SplitMix64::new(SplitMix64::new(seed).next()),
            forall_failed: false,
            real: None,
            host: None,
            main: false,
        }
    }

    /// The run's host I/O, made on first use; `Err` when the poller
    /// cannot be made.
    pub(crate) fn host(&mut self) -> std::io::Result<&mut crate::host::Host> {
        let host = match self.host.take() {
            Some(h) => h,
            None => Box::new(crate::host::Host::new()?),
        };
        Ok(self.host.insert(host))
    }

    /// Whether any live task waits on the host: only then does a
    /// decision look at the poller (design 844).
    pub(crate) fn host_waits(&self) -> bool {
        self.host.is_some()
            && self.sched.live.iter().any(|i| {
                self.sched.tasks.get(*i as usize).is_some_and(|t| {
                    matches!(
                        t.state,
                        crate::sched::TState::Blocked(crate::sched::Wait::Host(_))
                    )
                })
            })
    }

    /// Waits on the poller until it reports something or the clock
    /// reaches `until` (no bound with `None`), then moves the clock up to
    /// the host's. A failed wait marks the host broken, which wakes every
    /// host waiter.
    pub(crate) fn wait_host(&mut self, until: Option<i128>) {
        let timeout = match (until, &self.real) {
            (Some(t), Some(w)) => Some(std::time::Duration::from_nanos(
                u64::try_from(t.saturating_sub(w.now()).max(0)).unwrap_or(u64::MAX),
            )),
            (Some(_), None) => Some(std::time::Duration::ZERO),
            (None, _) => None,
        };
        if let Some(h) = &mut self.host
            && h.broken.is_none()
            && let Err(e) = h.poller.wait(timeout)
        {
            h.broken = Some(format!("waiting on the host failed: {e}"));
        }
        self.sync();
    }

    /// Whether host wait `h` can go on: the poller reported it, or the
    /// host broke.
    pub(crate) fn host_ready(&self, h: crate::sched::HostWait) -> bool {
        self.host.as_ref().is_some_and(|host| {
            host.broken.is_some()
                || match h {
                    crate::sched::HostWait::Fd(w) => host.poller.ready(w),
                    crate::sched::HostWait::Job(j) => host.poller.finished(j),
                    crate::sched::HostWait::Sock(w, d) => host.poller.level_ready(w, d),
                }
        })
    }

    /// Whether the scheduler's draws are recorded: under a simulated
    /// `main` only (design 715, "The trace").
    pub(crate) fn tracing(&self) -> bool {
        self.main && self.real.is_none()
    }

    /// The world `agl run` gives `main` (design 586): the clock starts at
    /// the host's time, `Rand` reads the operating system's entropy
    /// (decision AR-25), and the scheduler is seeded with 0 (decision
    /// AR-11).
    pub(crate) fn real() -> Self {
        let wall = crate::host::Wall::start();
        let now = wall.now();
        World {
            now,
            start: now,
            real: Some(wall),
            rand: Rand::Host(Box::new(crate::host::Entropy::new())),
            table_seed: crate::host::table_seed(),
            ..World::new(0)
        }
    }

    /// Under the real `Io`, moves the clock up to the host's; it never
    /// goes back. A no-op under simulation.
    pub(crate) fn sync(&mut self) {
        if let Some(w) = &self.real {
            self.now = self.now.max(w.now());
        }
    }

    /// Moves the clock to `to` when that is later. Under the real `Io`
    /// the host thread sleeps until the host's clock reaches it first, so
    /// a sleep, a timer or a deadline takes real time (IMP-18).
    pub(crate) fn wait_until(&mut self, to: i128) {
        if let Some(w) = &self.real {
            w.sleep_until(to);
        }
        self.now = self.now.max(to);
        self.sync();
    }

    /// Trades what a test's `Io` observes (the clock, files, environment,
    /// console, log, scripted programs and hosts, stand-ins, listeners and
    /// `Rand`, and the `t.forall` stream and flag) with `other`'s: a
    /// `t.forall` run sees a fresh world this way, so a nested `t.forall`
    /// draws from the run's seed and a replay draws the same. The
    /// scheduler, scopes and resources stay the test's, so its tasks and
    /// step budget carry across runs.
    pub(crate) fn trade_observed(&mut self, other: &mut World) {
        std::mem::swap(&mut self.now, &mut other.now);
        std::mem::swap(&mut self.start, &mut other.start);
        std::mem::swap(&mut self.files, &mut other.files);
        std::mem::swap(&mut self.env, &mut other.env);
        std::mem::swap(&mut self.platform, &mut other.platform);
        std::mem::swap(&mut self.stdin, &mut other.stdin);
        std::mem::swap(&mut self.printed, &mut other.printed);
        std::mem::swap(&mut self.log, &mut other.log);
        std::mem::swap(&mut self.programs, &mut other.programs);
        std::mem::swap(&mut self.hosts, &mut other.hosts);
        std::mem::swap(&mut self.stand_ins, &mut other.stand_ins);
        std::mem::swap(&mut self.listeners, &mut other.listeners);
        std::mem::swap(&mut self.rand, &mut other.rand);
        std::mem::swap(&mut self.forall, &mut other.forall);
        std::mem::swap(&mut self.forall_failed, &mut other.forall_failed);
    }

    /// A world that holds nothing, left in a task's place while another
    /// task holds the real one; it allocates nothing.
    pub(crate) fn empty() -> Self {
        World {
            now: 0,
            start: 0,
            scopes: Slots::new(),
            files: BTreeMap::new(),
            env: BTreeMap::new(),
            platform: None,
            stdin: VecDeque::new(),
            printed: Vec::new(),
            log: Vec::new(),
            programs: BTreeMap::new(),
            hosts: BTreeMap::new(),
            stand_ins: BTreeMap::new(),
            others: Slots::new(),
            current: WorldRef::default(),
            integration: false,
            test: None,
            rand: Rand::Sim(SplitMix64::new(0)),
            table_seed: 0,
            res: Slots::new(),
            live_res: Vec::new(),
            live_foreign: BTreeSet::new(),
            given: BTreeSet::new(),
            given_room: GIVEN_ROOM,
            foreign_seen: 0,
            listeners: BTreeMap::new(),
            sched: crate::sched::Sched::new(0),
            forall: SplitMix64::new(0),
            forall_failed: false,
            real: None,
            host: None,
            main: false,
        }
    }

    /// A new second world seeded with `seed` (`t.simulated`). Those nothing
    /// names any more go first, so a loop that makes one a pass holds one.
    pub(crate) fn add_world(&mut self, seed: u64) -> WorldRef {
        self.sweep();
        let id = self.others.next_id().unwrap_or(u32::MAX);
        let side = Arc::new(SideId(id));
        let mut files = BTreeMap::new();
        files.insert(String::new(), Node::Dir { modified: self.now });
        self.others.push(Side {
            files,
            rand: Some(Rand::Sim(SplitMix64::new(seed))),
            handle: Arc::downgrade(&side),
            ..Side::default()
        });
        WorldRef(Some(side))
    }

    /// Makes world `to`'s state the one the per-world fields hold, and
    /// returns the world that held them, for the caller to switch back.
    pub(crate) fn switch(&mut self, to: WorldRef) -> WorldRef {
        let (was, now) = (self.current.id(), to.id());
        if was != now {
            self.trade(was);
            self.trade(now);
        }
        std::mem::replace(&mut self.current, to)
    }

    /// Swaps the per-world fields with side `k`; the test's world has
    /// none.
    fn trade(&mut self, k: Option<u32>) {
        let Some(side) = k.and_then(|k| self.others.get_mut(k as usize)) else {
            return;
        };
        std::mem::swap(&mut self.files, &mut side.files);
        std::mem::swap(&mut self.env, &mut side.env);
        std::mem::swap(&mut self.platform, &mut side.platform);
        std::mem::swap(&mut self.stdin, &mut side.stdin);
        std::mem::swap(&mut self.printed, &mut side.printed);
        std::mem::swap(&mut self.log, &mut side.log);
        std::mem::swap(&mut self.programs, &mut side.programs);
        std::mem::swap(&mut self.hosts, &mut side.hosts);
        std::mem::swap(&mut self.stand_ins, &mut side.stand_ins);
        std::mem::swap(&mut self.listeners, &mut side.listeners);
        if let Some(r) = side.rand.as_mut() {
            std::mem::swap(&mut self.rand, r);
        }
    }

    /// A child scope of `parent` whose deadline is `limit` from now, or
    /// the parent's when that is earlier.
    pub(crate) fn child(&mut self, parent: u32, limit: Option<i128>) -> u32 {
        self.sync();
        let inherited = self.deadline(parent);
        let own = limit.map(|l| self.now.saturating_add(l.max(0)));
        let deadline = match (inherited, own) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let id = self.scopes.next_id().unwrap_or(u32::MAX);
        self.scopes.push(Scope {
            parent: Some(parent),
            deadline,
            cancelled: false,
            shield: false,
        });
        id
    }

    /// A shielded child of `parent` (DOC-SPEC 11): its deadline is `limit`
    /// from now, its own, and nothing above it reaches it.
    pub(crate) fn shielded(&mut self, parent: u32, limit: i128) -> u32 {
        self.sync();
        let id = self.scopes.next_id().unwrap_or(u32::MAX);
        self.scopes.push(Scope {
            parent: Some(parent),
            deadline: Some(self.now.saturating_add(limit.max(0))),
            cancelled: false,
            shield: true,
        });
        id
    }

    /// Cancels `scope`, and so its descendants up to a shield. Whether it
    /// was not cancelled before.
    pub(crate) fn cancel(&mut self, scope: u32) -> bool {
        self.scopes
            .get_mut(scope as usize)
            .is_some_and(|s| !std::mem::replace(&mut s.cancelled, true))
    }

    /// The earliest deadline of `scope` and its ancestors, up to and
    /// including the nearest shield.
    pub(crate) fn deadline(&self, scope: u32) -> Option<i128> {
        let mut best: Option<i128> = None;
        let mut at = Some(scope);
        while let Some(s) = at.and_then(|i| self.scopes.get(i as usize)) {
            if let Some(d) = s.deadline {
                best = Some(best.map_or(d, |b| b.min(d)));
            }
            at = if s.shield { None } else { s.parent };
        }
        best
    }

    /// Whether a blocking operation through `scope` returns
    /// `Err(Cancelled)` now (DOC-SPEC 8 "Scope", decision SM-2): the scope
    /// or an ancestor is cancelled, or a deadline is at or before now. A
    /// passed deadline cancels the scope that holds it.
    pub(crate) fn blocked(&mut self, scope: u32) -> bool {
        let now = self.now;
        let mut at = Some(scope);
        let mut hit = false;
        while let Some(i) = at {
            let Some(s) = self.scopes.get_mut(i as usize) else {
                break;
            };
            if s.deadline.is_some_and(|d| d <= now) {
                s.cancelled = true;
            }
            hit |= s.cancelled;
            at = if s.shield { None } else { s.parent };
        }
        hit
    }

    /// Moves the clock `span` forward (a negative span leaves it, decision
    /// SM-12); `None` when that is past `Instant`'s range, the clock unmoved.
    /// Under the real `Io` it takes that long ([`World::wait_until`]).
    pub(crate) fn advance(&mut self, span: i128) -> Option<()> {
        let to = self.now.checked_add(span.max(0))?;
        i64::try_from(to).ok()?;
        self.wait_until(to);
        Some(())
    }
}

// ---- paths (decision SM-9) ----

/// The canonical form of `path` under view root `root`: `/`-separated
/// segments with `.` and empty segments dropped and `..` resolved. `None`
/// when it climbs above the root.
pub(crate) fn resolve(root: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let tail = parts.join("/");
    Some(match (root.is_empty(), tail.is_empty()) {
        (true, _) => tail,
        (false, true) => root.to_string(),
        (false, false) => format!("{root}/{tail}"),
    })
}

/// The parent of a canonical path; the root's parent is itself.
pub(crate) fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| path.get(..i).unwrap_or(""))
}

/// The last segment of a canonical path.
pub(crate) fn base_name(path: &str) -> &str {
    path.rfind('/')
        .map_or(path, |i| path.get(i + 1..).unwrap_or(""))
}

// ---- RFC 3339 (decision SM-3) ----
//
// `agl-rt/src/time.rs` mirrors the civil-date helpers, the parse grammar and
// the writer below for `agl build`: change one, change the other.

fn days_from_civil(y: i128, m: i128, d: i128) -> i128 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i128) -> (i128, i128, i128) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_in_month(y: i128, m: i128) -> i128 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// An instant (nanoseconds since 1970) as RFC 3339 text in UTC: a zero
/// fraction is dropped, any other is written with nine digits.
pub(crate) fn to_rfc3339(ns: i128) -> String {
    let secs = ns.div_euclid(NS_PER_SEC);
    let frac = ns.rem_euclid(NS_PER_SEC);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let mut out = format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}");
    if frac != 0 {
        out.push_str(&format!(".{frac:09}"));
    }
    out.push('Z');
    out
}

/// Reads `YYYY-MM-DDTHH:MM:SS[.fraction](Z|±HH:MM)`; `T` may be `t` or a
/// space, `Z` may be `z`.
pub(crate) fn parse_rfc3339(text: &str) -> Option<i128> {
    let b = text.as_bytes();
    let num = |from: usize, len: usize| -> Option<i128> {
        let s = b.get(from..from + len)?;
        if !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(s).ok()?.parse().ok()
    };
    let sep = |at: usize, cs: &[u8]| b.get(at).is_some_and(|c| cs.contains(c));
    if !(sep(4, b"-") && sep(7, b"-") && sep(10, b"Tt ") && sep(13, b":") && sep(16, b":")) {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, s) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let mut at = 19;
    let mut frac: i128 = 0;
    if b.get(at) == Some(&b'.') {
        at += 1;
        let begin = at;
        while b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        let digits = at - begin;
        if digits == 0 || digits > 9 {
            return None;
        }
        frac = num(begin, digits)? * 10_i128.pow(u32::try_from(9 - digits).ok()?);
    }
    let offset = match b.get(at)? {
        b'Z' | b'z' => {
            at += 1;
            0
        }
        c @ (b'+' | b'-') => {
            if !sep(at + 3, b":") {
                return None;
            }
            let (oh, om) = (num(at + 1, 2)?, num(at + 4, 2)?);
            if oh > 23 || om > 59 {
                return None;
            }
            at += 6;
            let o = oh * 3600 + om * 60;
            if *c == b'-' { -o } else { o }
        }
        _ => return None,
    };
    if at != b.len() {
        return None;
    }
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s - offset;
    Some(secs * NS_PER_SEC + frac)
}

/// `Duration`'s `Show` (decision SM-5): the largest of `h`, `m`, `s`, `ms`,
/// `us` and `ns` that divides it exactly.
pub(crate) fn show_duration(ns: i128) -> String {
    if ns == 0 {
        return "0s".into();
    }
    const UNITS: [(i128, &str); 6] = [
        (3_600 * NS_PER_SEC, "h"),
        (60 * NS_PER_SEC, "m"),
        (NS_PER_SEC, "s"),
        (1_000_000, "ms"),
        (1_000, "us"),
        (1, "ns"),
    ];
    for (size, unit) in UNITS {
        if ns % size == 0 {
            return format!("{}{unit}", ns / size);
        }
    }
    format!("{ns}ns")
}

/// `string.debug` of a `Duration`: the `std.time` call that builds it.
pub(crate) fn debug_duration(ns: i128) -> String {
    const CALLS: [(i128, &str); 6] = [
        (3_600 * NS_PER_SEC, "hours"),
        (60 * NS_PER_SEC, "minutes"),
        (NS_PER_SEC, "seconds"),
        (1_000_000, "ms"),
        (1_000, "us"),
        (1, "ns"),
    ];
    for (size, call) in CALLS {
        if ns != 0 && ns % size == 0 {
            return format!("time.{call}({})", ns / size);
        }
    }
    "time.ns(0)".into()
}

/// The slot lifecycle of `World::res` (designs 044 and 048).
impl World {
    /// A new slot holding `r`, and the program's handle of it.
    pub(crate) fn alloc(&mut self, r: crate::natives::stream::Res) -> Arc<ResId> {
        self.make_room();
        let id = self.res.next_id().unwrap_or(u32::MAX);
        let h = Arc::new(ResId(id, Kind::Std));
        self.res.push(ResSlot {
            res: Some(r),
            handle: Arc::downgrade(&h),
        });
        self.live_res.push(id);
        h
    }

    /// Puts resource `r` back in slot `id` after a call held it. Should
    /// its handle have gone meanwhile, the slot rejoins the walk, made
    /// again if the walk let it go, so the resource is still released.
    pub(crate) fn put_back(&mut self, id: u32, r: crate::natives::stream::Res) {
        if let Some(slot) = self.res.get_mut(id as usize) {
            slot.res = Some(r);
            if slot.handle.strong_count() == 0 {
                self.live_res.push(id);
            }
        } else {
            let slot = ResSlot {
                res: Some(r),
                handle: Weak::new(),
            };
            self.res.restore(id, slot);
            self.live_res.push(id);
        }
    }

    /// The release walk (design 048, #204): frees each slot whose handle
    /// no copy holds and runs its abandon action, and each channel and
    /// cell no handle reaches with what it holds, until none is left. A
    /// resource held by another (a reader over a reader) is freed in the
    /// round after its owner. Runs at every scheduling decision and before
    /// a lookup that a released resource could change, so no switch point
    /// sees a released resource whose abandon action has not run. No
    /// abandon action here runs program code, so their order cannot be
    /// seen. It visits only the slots of `live_res` (#223).
    pub(crate) fn sweep(&mut self) {
        let mut look = self.sched.handle_dropped();
        loop {
            // A task first: what it left may be a channel's last handle.
            let tasks = look && self.free_unheld_tasks();
            // So may a second world's stand-in.
            let unnamed = |s: &Side| s.handle.strong_count() == 0;
            let sides = look && !self.others.take_where(unnamed).is_empty();
            let unheld = (look && self.sched.free_unheld()) || tasks || sides;
            look = true;
            let mut freed = Vec::new();
            let res = &mut self.res;
            self.live_res.retain(|id| {
                if res
                    .get(*id as usize)
                    .is_some_and(|s| s.handle.strong_count() > 0)
                {
                    return true;
                }
                freed.extend(res.remove(*id).and_then(|s| s.res));
                false
            });
            if freed.is_empty() && !unheld {
                return;
            }
            for r in freed {
                self.abandon(r);
            }
        }
    }

    /// `r`'s abandon action: dropping it discards what it holds and ends
    /// its side of a connection (NS-4); a listener also drops its backlog.
    fn abandon(&mut self, r: crate::natives::stream::Res) {
        // A real file reader's pending job goes with it (design 846).
        if let Some(j) = crate::natives::stream::host_job(&r)
            && let Some(h) = &mut self.host
        {
            h.poller.abandon(j);
        }
        if let crate::natives::stream::Res::Listener(l) = r {
            crate::natives::net::close_listener(self, &l);
        }
    }

    /// A new slot holding a value of foreign resource type `ty`, live, and
    /// the program's handle of it (design 275), made at `made`. It never
    /// joins `live_res`.
    pub(crate) fn alloc_foreign(&mut self, ty: agl_ir::TypeId, made: agl_ir::Loc) -> Arc<ResId> {
        let id = self.res.next_id().unwrap_or(u32::MAX);
        let h = Arc::new(ResId(id, Kind::Foreign));
        self.res.push(ResSlot {
            res: Some(crate::natives::stream::Res::Foreign { ty, made }),
            handle: Arc::downgrade(&h),
        });
        self.live_foreign.insert(id);
        h
    }

    /// The foreign resource type of slot `id`, while it is not released.
    pub(crate) fn foreign_ty(&self, id: u32) -> Option<agl_ir::TypeId> {
        match self.res.get(id as usize)?.res {
            Some(crate::natives::stream::Res::Foreign { ty, .. }) => Some(ty),
            _ => None,
        }
    }

    /// Whether foreign slot `id` is live: neither released nor given away.
    pub(crate) fn is_live_foreign(&self, id: u32) -> bool {
        self.live_foreign.contains(&id)
    }

    /// Foreign slot `id` given to a stand-in, which is C (decision SH-4):
    /// no abandon action runs for it until a stand-in gives it back.
    pub(crate) fn give_away(&mut self, id: u32) {
        if !self.live_foreign.remove(&id) {
            return;
        }
        if self.given.len() >= self.given_room {
            // One no handle reaches cannot come back.
            let res = &mut self.res;
            self.given.retain(|g| {
                let held = res
                    .get(*g as usize)
                    .is_some_and(|s| s.handle.strong_count() > 0);
                if !held {
                    res.remove(*g);
                }
                held
            });
            self.given_room = GIVEN_ROOM.max(2 * self.given.len());
        }
        self.given.insert(id);
    }

    /// Foreign slot `id`, given away, returned by a stand-in: live again.
    pub(crate) fn revive(&mut self, id: u32) {
        if self.foreign_ty(id).is_none() || !self.live_foreign.insert(id) {
            return;
        }
        self.given.remove(&id);
    }

    /// Releases live foreign slot `id` for its abandon action: its type
    /// and where it was made, or `None` when it was not live.
    pub(crate) fn release_foreign(&mut self, id: u32) -> Option<(agl_ir::TypeId, agl_ir::Loc)> {
        if !self.live_foreign.remove(&id) {
            return None;
        }
        match self.res.remove(id)?.res {
            Some(crate::natives::stream::Res::Foreign { ty, made }) => Some((ty, made)),
            _ => None,
        }
    }

    /// Whether a foreign handle may have been dropped since the last call
    /// that said so: the eager walk need not look otherwise.
    pub(crate) fn foreign_dropped(&mut self) -> bool {
        let now = FOREIGN_DROPS.load(Ordering::Relaxed);
        let changed = now != self.foreign_seen;
        self.foreign_seen = now;
        changed
    }

    /// The newest live foreign slot no handle holds, if any.
    pub(crate) fn dead_foreign(&self) -> Option<u32> {
        self.live_foreign.iter().rev().copied().find(|&id| {
            self.res
                .get(id as usize)
                .is_some_and(|s| s.handle.strong_count() == 0)
        })
    }

    /// Whether foreign slot `id` is live and no handle holds it.
    pub(crate) fn foreign_dead(&self, id: u32) -> bool {
        self.is_live_foreign(id)
            && self
                .res
                .get(id as usize)
                .is_some_and(|s| s.handle.strong_count() == 0)
    }

    /// Whether anything answers at lower-case host `key`: a listener or an
    /// `http.serve` at any port, or a `testing.host`.
    pub(crate) fn answers(&self, key: &str) -> bool {
        self.hosts.contains_key(key) || self.listeners.keys().any(|(h, _)| h == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix64_matches_the_reference_vectors() {
        let mut r = SplitMix64::new(0);
        assert_eq!(r.next(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(r.next(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(r.next(), 0x06c4_5d18_8009_454f);
        let mut r = SplitMix64::new(0);
        assert_eq!(
            r.int(i128::from(i64::MIN), i128::from(i64::MAX)),
            Some(7_070_836_379_803_831_727)
        );
        assert_eq!(r.int(3, 2), None);
    }

    // A second world goes once no capability, writer or listener names it
    // (design 926, Part E), and never while its state is swapped in.
    #[test]
    fn a_second_world_goes_with_its_last_name() {
        let mut w = World::new(1);
        for seed in 0..100 {
            drop(w.add_world(seed));
        }
        assert_eq!((w.others.held(), w.others.peak()), (1, 1));

        let k = w.add_world(7);
        let fs = k.clone();
        let was = w.switch(k);
        w.env.insert("K".into(), "v".into());
        w.sweep();
        assert_eq!(w.others.held(), 1);
        let k = w.switch(was);
        assert!(w.env.is_empty(), "the test's world is back");
        drop(k);
        w.sweep();
        assert_eq!(w.others.held(), 1, "a view of it still names it");
        let was = w.switch(fs);
        assert_eq!(w.env.len(), 1);
        drop(w.switch(was));
        w.sweep();
        assert_eq!(w.others.held(), 0);
    }

    #[test]
    fn rfc3339_round_trips() {
        assert_eq!(to_rfc3339(EPOCH), "2000-01-01T00:00:00Z");
        let t = parse_rfc3339("2024-02-29T12:30:45.5Z").unwrap_or_default();
        assert_eq!(to_rfc3339(t), "2024-02-29T12:30:45.500000000Z");
        let o = parse_rfc3339("2024-03-01T01:00:00+02:00").unwrap_or_default();
        assert_eq!(to_rfc3339(o), "2024-02-29T23:00:00Z");
        assert_eq!(parse_rfc3339("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_rfc3339("2024-01-01T00:00:00"), None);
        assert_eq!(parse_rfc3339("1969-12-31T23:59:59Z"), Some(-NS_PER_SEC));
        assert_eq!(to_rfc3339(-1), "1969-12-31T23:59:59.999999999Z");
    }

    #[test]
    fn paths_resolve_inside_their_root() {
        assert_eq!(resolve("", "/a/./b//c/../d").as_deref(), Some("a/b/d"));
        assert_eq!(resolve("data", "../x"), None);
        assert_eq!(resolve("data", "in/../x").as_deref(), Some("data/x"));
        assert_eq!(resolve("data", "").as_deref(), Some("data"));
        assert_eq!(parent("a/b"), "a");
        assert_eq!(parent("a"), "");
        assert_eq!(base_name("a/b"), "b");
    }

    #[test]
    fn durations_show_in_their_largest_unit() {
        assert_eq!(show_duration(800_000_000), "800ms");
        assert_eq!(show_duration(120 * NS_PER_SEC), "2m");
        assert_eq!(show_duration(-5), "-5ns");
        assert_eq!(show_duration(0), "0s");
        assert_eq!(debug_duration(800_000_000), "time.ms(800)");
        assert_eq!(debug_duration(0), "time.ns(0)");
    }

    #[test]
    fn int_draws_again_above_the_last_whole_span() {
        // A span of 2^63 + 1 accepts outputs below 2^63 + 1 only; seed 0's
        // first output, 0xe220a8397b1dcdaf, is above it and drawn again.
        let span = (1i128 << 63) + 1;
        assert!(i128::from(SplitMix64::new(0).next()) >= span);
        let mut raw = SplitMix64::new(0);
        let want = loop {
            let x = i128::from(raw.next());
            if x < span {
                break x % span;
            }
        };
        let mut r = SplitMix64::new(0);
        assert_eq!(r.int(0, span - 1), Some(want));
        assert_eq!(r.0, raw.0);
    }

    #[test]
    fn a_passed_deadline_cancels_its_scope_only() {
        let mut w = World::new(0);
        let inner = w.child(0, Some(800_000_000));
        w.now += 800_000_000;
        assert!(w.blocked(inner));
        assert!(!w.blocked(0));
    }

    #[test]
    fn a_shield_stops_cancellation_and_deadlines_from_above() {
        let mut w = World::new(0);
        let outer = w.child(0, Some(10));
        let safe = w.shielded(outer, 1_000);
        let deep = w.child(safe, Some(5_000));
        w.cancel(outer);
        assert!(w.blocked(outer));
        assert!(!w.blocked(safe));
        assert_eq!(w.deadline(deep), Some(w.now + 1_000));
        w.now += 1_000;
        assert!(w.blocked(deep));
    }

    #[test]
    fn foreign_slots_are_freed_newest_first_and_only_while_live() {
        let mut w = World::new(0);
        let at = agl_ir::Loc::default();
        let a = w.alloc_foreign(3, at);
        let b = w.alloc_foreign(4, at);
        let (ia, ib) = (a.0, b.0);
        w.foreign_dropped();
        w.give_away(ia);
        assert_eq!(w.given.len(), 1);
        drop(a);
        assert!(w.foreign_dropped(), "a handle's drop is seen");
        assert_eq!(w.dead_foreign(), None, "a given-away slot is C's");
        w.revive(ia);
        assert!(w.given.is_empty());
        w.revive(ia);
        assert!(w.given.is_empty(), "a live slot is not revived twice");
        assert_eq!(w.dead_foreign(), Some(ia));
        drop(b);
        assert_eq!(w.dead_foreign(), Some(ib), "the newest slot first");
        w.sweep();
        assert_eq!(w.foreign_ty(ib), Some(4), "the sweep leaves foreign slots");
        assert_eq!(w.release_foreign(ib), Some((4, at)));
        assert_eq!(w.release_foreign(ib), None);
        w.revive(ib);
        assert_eq!(w.dead_foreign(), Some(ia), "a released slot stays released");
    }

    #[test]
    fn the_clock_stays_within_an_instant() {
        let mut w = World::new(0);
        let room = i128::from(i64::MAX) - w.now;
        assert_eq!(w.advance(room + 1), None);
        assert_eq!(w.now, w.start);
        assert_eq!(w.advance(room), Some(()));
        assert_eq!(w.advance(-1), Some(()));
        assert_eq!(w.now, i128::from(i64::MAX));
    }

    #[test]
    fn the_real_clock_follows_the_host_and_waiting_takes_real_time() {
        // Before the world reads its clock, so a pause between them only adds.
        let host = std::time::Instant::now();
        let mut w = World::real();
        assert!(w.now > EPOCH);
        let to = w.now + 5_000_000;
        w.wait_until(to);
        assert!(host.elapsed() >= std::time::Duration::from_millis(5));
        assert!(w.now >= to);
        let before = w.now;
        std::thread::sleep(std::time::Duration::from_millis(2));
        w.sync();
        assert!(w.now >= before + 2_000_000);
        // A simulated clock never moves by itself.
        let mut s = World::new(0);
        s.sync();
        assert_eq!(s.now, EPOCH);
    }
}
