//! The lists a scheduling decision works from (DOC-SPEC 11, Scheduling;
//! design 926), so that it costs the same however many tasks are parked:
//! the live tasks, the ready ones in the [`Order`] the scheduler picks by,
//! the *candidates* a decision judges, and the parked tasks a clock instant
//! may wake.
//!
//! A task is its [`Node`] here. What a parked task waits for keeps a
//! [`Waiters`] list, which the task joins with a [`Link`] of its own. An
//! event never makes a task ready: [`Waiters::wake`] queues the tasks in
//! the list as candidates, and the next decision judges each. Links and
//! nodes live in the task's record, so an event names its waiters at no
//! cost, and a park allocates nothing.
//!
//! Each worker has candidates and a line of ready tasks of its own, its
//! [`Lane`] (design 997, choice 4), so a task goes to the worker that woke it.
//! The scheduler's lock guards them all. A node stays at its address, and in
//! no list, queue or heap once its task has ended but its group's chain,
//! so the record can go with the stack (design 926, Part D).

use crate::grow::Grow;
use core::ptr::null_mut;

/// A parked task's place in one [`Waiters`] list.
pub(crate) struct Link {
    prev: *mut Link,
    next: *mut Link,
    /// The list it is in, null when in none.
    list: *mut Waiters,
    /// Whether its task was woken: it is counted in the list
    /// ([`Waiters::kept`]), no longer linked.
    kept: bool,
    node: *mut Node,
    /// Whether the operation it waits for is one the task was woken for
    /// ([`Node::grant`]). It outlasts the wait, until the next.
    granted: bool,
}

impl Link {
    const fn new(node: *mut Node) -> Link {
        Link {
            prev: null_mut(),
            next: null_mut(),
            list: null_mut(),
            kept: false,
            node,
            granted: false,
        }
    }

    /// Puts `l`, in no list, at the end of `list`.
    ///
    /// # Safety
    /// Both live, and stay at their addresses until `l` leaves.
    unsafe fn join(l: *mut Link, list: *mut Waiters) {
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let last = core::mem::replace(&mut (*list).last, l);
            (*l).list = list;
            (*l).granted = false;
            (*l).prev = last;
            (*l).next = null_mut();
            if last.is_null() {
                (*list).first = l;
            } else {
                (*last).next = l;
            }
        }
    }

    /// Takes `l` out of its list, if it is in one.
    ///
    /// # Safety
    /// `l` is live, and so is the list it is in.
    unsafe fn leave(l: *mut Link) {
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let list = core::mem::replace(&mut (*l).list, null_mut());
            if list.is_null() {
                return;
            }
            if core::mem::replace(&mut (*l).kept, false) {
                (*list).kept -= 1;
                return;
            }
            Link::unlink(l, list);
        }
    }

    /// The task of `l` was woken. What it was woken for stays its own: `l`
    /// is counted in its list, no longer linked, so what looks through the
    /// list never passes it again. Woken for something else, it leaves.
    ///
    /// # Safety
    /// As [`Link::leave`].
    unsafe fn keep(l: *mut Link) {
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let list = (*l).list;
            if !(*l).granted {
                Link::leave(l);
            } else if !list.is_null() && !core::mem::replace(&mut (*l).kept, true) {
                Link::unlink(l, list);
                (*list).kept += 1;
            }
        }
    }

    /// # Safety
    /// `l` is linked in `list`, both live.
    unsafe fn unlink(l: *mut Link, list: *mut Waiters) {
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let (prev, next) = ((*l).prev, (*l).next);
            if prev.is_null() {
                (*list).first = next;
            } else {
                (*prev).next = next;
            }
            if next.is_null() {
                (*list).last = prev;
            } else {
                (*next).prev = prev;
            }
        }
    }

    /// Whether fewer than `most` links are kept in the list of `l` or,
    /// those of its own task aside, ahead of it. It looks at no more than
    /// those ahead.
    ///
    /// # Safety
    /// `l` is live, and linked in a list.
    unsafe fn among(l: *const Link, most: usize) -> bool {
        if most == usize::MAX {
            return true;
        }
        let mut at = l;
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let mut left = most.saturating_sub((*(*l).list).kept);
            while left > 0 {
                at = (*at).prev;
                if at.is_null() {
                    return true;
                }
                left -= usize::from((*at).node != (*l).node);
            }
        }
        false
    }
}

/// The tasks parked on one thing, the longest waiting first: a channel's
/// receivers, a task's joiner, the readers of a socket. It stays at its
/// address while any is linked.
pub(crate) struct Waiters {
    first: *mut Link,
    last: *mut Link,
    /// How many links of woken tasks that have not run yet it counts:
    /// what each was woken for is not another's to take.
    kept: usize,
}

impl Waiters {
    pub(crate) const fn new() -> Waiters {
        Waiters {
            first: null_mut(),
            last: null_mut(),
            kept: 0,
        }
    }

    /// Whether a task is in the list: parked, or woken for what the list is
    /// for and yet to run.
    pub(crate) fn any(&self) -> bool {
        !self.first.is_null() || self.kept > 0
    }

    /// The parked task that has waited longest, if one is parked.
    pub(crate) fn oldest(&self) -> Option<*mut Node> {
        // SAFETY: a listed link is live.
        unsafe { self.first.as_ref() }.map(|l| l.node)
    }

    /// Queues every parked task in the list: each whose wait can end is
    /// ready at the next decision.
    pub(crate) fn wake(&self) {
        self.wake_first(usize::MAX);
    }

    /// As [`Waiters::wake`], for the `most` that have waited longest: no
    /// other can go on ([`Node::among`]).
    pub(crate) fn wake_first(&self, most: usize) {
        crate::sched::locked();
        let _mine = crate::races::mine();
        let mut l = self.first;
        let most = match most {
            usize::MAX => most,
            _ => most.saturating_sub(self.kept),
        };
        for _ in 0..most {
            if l.is_null() {
                return;
            }
            // SAFETY: a listed link, its node and the node's board are
            // live.
            unsafe {
                let n = (*l).node;
                (*(*(*n).board).lane()).queue.push(n);
                l = (*l).next;
            }
        }
    }
}

/// A node's neighbours in one [`Chain`].
struct Near {
    prev: *mut Node,
    next: *mut Node,
}

impl Near {
    const NONE: Near = Near {
        prev: null_mut(),
        next: null_mut(),
    };
}

/// The tasks not yet ended, in id order.
type Live = Chain<0>;
/// The tasks of one group, in the order spawned.
pub(crate) type Siblings = Chain<1>;

/// A list of nodes in the order added, which any leaves at once. A node
/// has a place for each `K`, so it can be in one chain of each kind.
pub(crate) struct Chain<const K: usize> {
    first: *mut Node,
    last: *mut Node,
    len: usize,
}

impl<const K: usize> Chain<K> {
    pub(crate) const fn new() -> Self {
        Chain {
            first: null_mut(),
            last: null_mut(),
            len: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Where `n` keeps its neighbours in a chain of this kind.
    fn near(n: *mut Node) -> *mut Near {
        const { assert!(K < 2) };
        // SAFETY: a live node, whose array holds place `K`.
        unsafe { (&raw mut (*n).near).cast::<Near>().add(K) }
    }

    /// Adds live node `n`, in no chain of this kind, at the end. It stays
    /// at its address until it leaves.
    pub(crate) fn add(&mut self, n: *mut Node) {
        // SAFETY: the caller's live node; a listed one is live.
        unsafe {
            (*Self::near(n)).prev = self.last;
            if self.last.is_null() {
                self.first = n;
            } else {
                (*Self::near(self.last)).next = n;
            }
        }
        self.last = n;
        self.len += 1;
    }

    /// Takes `n`, which is in this chain, out.
    pub(crate) fn remove(&mut self, n: *mut Node) {
        // SAFETY: a listed node and its neighbours are live.
        unsafe {
            let Near { prev, next } = core::ptr::replace(Self::near(n), Near::NONE);
            if prev.is_null() {
                self.first = next;
            } else {
                (*Self::near(prev)).next = next;
            }
            if next.is_null() {
                self.last = prev;
            } else {
                (*Self::near(next)).prev = prev;
            }
        }
        self.len -= 1;
    }

    /// The nodes in order. The one last given may leave, and be freed.
    pub(crate) fn iter(&self) -> impl Iterator<Item = *mut Node> + use<K> {
        let mut at = self.first;
        core::iter::from_fn(move || {
            let n = at;
            if n.is_null() {
                return None;
            }
            // SAFETY: a listed node is live.
            at = unsafe { (*Self::near(n)).next };
            Some(n)
        })
    }
}

/// The place of an item in no heap.
pub(crate) const NOWHERE: usize = usize::MAX;

/// A task, as the decision's lists hold it. It lives in the task's record.
pub(crate) struct Node {
    /// The task's id: the order [`Order::Drawn`] and a trace keep.
    pub(crate) id: u64,
    /// The board it is on; null for the part a worker has in a `par_map`,
    /// which is no task: it waits for nothing, and stands only in a line, so
    /// that the worker can run a task in between.
    board: *mut Board,
    queued: bool,
    next_queued: *mut Node,
    /// The task behind it in the ready set, under [`Order::Oldest`].
    next_ready: *mut Node,
    /// Its neighbours among the live tasks, and in its group.
    near: [Near; 2],
    /// When the heap wakes it, and its place there.
    due: i64,
    heap_at: usize,
    /// Parked on the host.
    host: bool,
    /// Its link for a wait on one thing, and those for a wait on several,
    /// `room` of them, kept for the next such wait.
    one: Link,
    several: *mut Link,
    room: usize,
}

impl Node {
    pub(crate) const fn new(id: u64) -> Node {
        Node {
            id,
            board: null_mut(),
            queued: false,
            next_queued: null_mut(),
            next_ready: null_mut(),
            near: [Near::NONE; 2],
            due: 0,
            heap_at: NOWHERE,
            host: false,
            one: Link::new(null_mut()),
            several: null_mut(),
            room: 0,
        }
    }

    /// Links `n`'s task, which is about to park, to `list`.
    ///
    /// # Safety
    /// `n` is on a board and in no list; `list` lives until `n` leaves it,
    /// in [`Board::take`]: past the decision that makes `n` ready.
    pub(crate) unsafe fn wait_on(n: *mut Node, list: *mut Waiters) {
        // SAFETY: the caller's.
        unsafe { Link::join(&raw mut (*n).one, list) };
    }

    /// Links `n`'s task, which is about to park, to each of the `count`
    /// lists `list` gives.
    ///
    /// # Safety
    /// As [`Node::wait_on`], for each list.
    pub(crate) unsafe fn wait_on_each(
        n: *mut Node,
        count: usize,
        list: impl Fn(usize) -> *mut Waiters,
    ) {
        // SAFETY: the caller's; no link of `n` is in a list, so the block
        // may move, and `count <= room` once it did.
        unsafe {
            if (*n).room < count {
                let Some(bytes) = count.checked_mul(core::mem::size_of::<Link>()) else {
                    crate::sys::out_of_memory();
                };
                if !(*n).several.is_null() {
                    crate::sys::free_raw((*n).several.cast());
                }
                (*n).several = crate::sys::alloc(bytes).cast();
                for i in 0..count {
                    (*n).several.add(i).write(Link::new(n));
                }
                (*n).room = count;
            }
            for i in 0..count {
                Link::join((*n).several.add(i), list(i));
            }
        }
    }

    /// Whether fewer than `most` other tasks are ahead of `n`'s in the
    /// list of its wait on one thing.
    ///
    /// # Safety
    /// `n` is live, and in that list.
    pub(crate) unsafe fn among(n: *mut Node, most: usize) -> bool {
        // SAFETY: the caller's.
        unsafe { Link::among(&raw const (*n).one, most) }
    }

    /// [`Node::among`] for list `i` of a wait on several.
    ///
    /// # Safety
    /// `n` is live, and waits on more than `i`.
    pub(crate) unsafe fn among_each(n: *mut Node, i: usize, most: usize) -> bool {
        // SAFETY: the caller's: `i < room`.
        unsafe { Link::among((*n).several.add(i), most) }
    }

    /// Records whether what `n` waits for in list `i` of several is kept
    /// for it, as it is made ready.
    ///
    /// # Safety
    /// As [`Node::among_each`].
    pub(crate) unsafe fn grant(n: *mut Node, i: usize, kept: bool) {
        // SAFETY: the caller's.
        unsafe { (*(*n).several.add(i)).granted = kept };
    }

    /// [`Node::grant`] for a wait on one list.
    ///
    /// # Safety
    /// `n` is live.
    pub(crate) unsafe fn grant_one(n: *mut Node, kept: bool) {
        // SAFETY: the caller's.
        unsafe { (*n).one.granted = kept };
    }

    /// What [`Node::grant`] recorded for `i` in the last wait of `n`.
    ///
    /// # Safety
    /// `n` is live, and last waited on more than `i`.
    pub(crate) unsafe fn granted(n: *mut Node, i: usize) -> bool {
        // SAFETY: the caller's.
        unsafe { (*(*n).several.add(i)).granted }
    }

    /// `n`'s task was woken: each list it waits in counts it ([`Link::keep`]).
    ///
    /// # Safety
    /// As [`Node::leave`].
    unsafe fn keep(n: *mut Node) {
        // SAFETY: the caller's; `several` holds `room` links.
        unsafe {
            Link::keep(&raw mut (*n).one);
            for i in 0..(*n).room {
                Link::keep((*n).several.add(i));
            }
        }
    }

    /// Takes `n`'s task out of every list it waits in.
    ///
    /// # Safety
    /// `n` is live, and so is each list it is in.
    unsafe fn leave(n: *mut Node) {
        // SAFETY: the caller's; `several` holds `room` links.
        unsafe {
            Link::leave(&raw mut (*n).one);
            for i in 0..(*n).room {
                Link::leave((*n).several.add(i));
            }
        }
    }
}

/// The candidates: tasks the next decision judges, each queued once, in
/// the order queued, which [`Order::Oldest`] keeps for those made ready.
struct Queue {
    first: *mut Node,
    /// The last, while there is a first.
    last: *mut Node,
}

impl Queue {
    fn push(&mut self, n: *mut Node) {
        // SAFETY: a node on this queue's board is live.
        unsafe {
            if core::mem::replace(&mut (*n).queued, true) {
                return;
            }
            (*n).next_queued = null_mut();
            if self.first.is_null() {
                self.first = n;
            } else {
                (*self.last).next_queued = n;
            }
        }
        self.last = n;
    }

    fn pop(&mut self) -> Option<*mut Node> {
        let n = self.first;
        if n.is_null() {
            return None;
        }
        // SAFETY: a queued node is live.
        unsafe {
            self.first = (*n).next_queued;
            (*n).queued = false;
        }
        Some(n)
    }
}

/// Which ready task a decision picks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Order {
    /// One draw among them in id order, as `agl run` picks (TK-2): a
    /// simulated program's.
    Drawn,
    /// The one ready longest, with no draw (BK-111): the real `Io`'s.
    Oldest,
}

impl Order {
    /// The order of the program that runs.
    pub(crate) fn of_program() -> Order {
        if crate::simulated() {
            Order::Drawn
        } else {
            Order::Oldest
        }
    }
}

/// Ready tasks in the order they became so, linked by
/// [`Node::next_ready`].
struct Line {
    first: *mut Node,
    /// The last, while there is a first.
    last: *mut Node,
    len: usize,
    /// How many at the front were there at the last [`Lane::mark`].
    old: usize,
}

/// What a worker has of the board: the candidates it queued, and the tasks
/// made ready of them.
pub(crate) struct Lane {
    queue: Queue,
    /// Those ready, under [`Order::Oldest`].
    line: Line,
    /// The task that gave up its turn, not yet ready, or null.
    aside: *mut Node,
    /// Its worker cancelled something, or saw the poller break, which may have
    /// ended any wait: every live task is a candidate.
    rescan: bool,
    /// The lane that joined the board before it.
    next: *mut Lane,
}

impl Lane {
    pub(crate) const fn new() -> Lane {
        Lane {
            queue: Queue {
                first: null_mut(),
                last: null_mut(),
            },
            line: Line {
                first: null_mut(),
                last: null_mut(),
                len: 0,
                old: 0,
            },
            aside: null_mut(),
            rescan: false,
            next: null_mut(),
        }
    }

    /// Whether it has neither a candidate nor a ready task.
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.first.is_null() && self.line.first.is_null() && !self.rescan
    }

    /// The tasks ready now are old from here on.
    pub(crate) fn mark(&mut self) {
        self.line.old = self.line.len;
    }

    /// Whether the first of the line was ready at the last [`Lane::mark`].
    pub(crate) fn has_old(&self) -> bool {
        self.line.old > 0
    }

    /// Whether a task is ready.
    pub(crate) fn has_ready(&self) -> bool {
        !self.line.first.is_null()
    }
}

impl Line {
    fn push(&mut self, n: *mut Node) {
        // SAFETY: a listed node is live.
        unsafe {
            (*n).next_ready = null_mut();
            if self.first.is_null() {
                self.first = n;
            } else {
                (*self.last).next_ready = n;
            }
        }
        self.last = n;
        self.len += 1;
    }

    /// Takes the first out, if there is one.
    fn shift(&mut self) {
        if !self.first.is_null() {
            // SAFETY: a listed node is live.
            self.first = unsafe { (*self.first).next_ready };
            self.len -= 1;
            self.old = self.old.saturating_sub(1);
        }
    }
}

/// What a [`Heap`] holds, by pointer.
pub(crate) trait Timed {
    /// What the heap orders by; it does not change while in one.
    type Key: Ord;
    /// # Safety
    /// `t` is live.
    unsafe fn key(t: *mut Self) -> Self::Key;
    /// Where `t` keeps its place in the heap, [`NOWHERE`] in none.
    ///
    /// # Safety
    /// `t` is live.
    unsafe fn place(t: *mut Self) -> *mut usize;
}

/// Tasks due at one instant go by id.
impl Timed for Node {
    type Key = (i64, u64);

    unsafe fn key(t: *mut Node) -> (i64, u64) {
        // SAFETY: the caller's.
        unsafe { ((*t).due, (*t).id) }
    }

    unsafe fn place(t: *mut Node) -> *mut usize {
        // SAFETY: the caller's.
        unsafe { &raw mut (*t).heap_at }
    }
}

/// A binary heap, the least key first, each item of which knows its
/// place, so any can be taken out: the parked tasks by [`Node::due`], and
/// the channels with an `after` timer pending. An item stays live, at its
/// address, while in it.
pub(crate) struct Heap<T: Timed>(Grow<*mut T>);

impl<T: Timed> Heap<T> {
    pub(crate) const fn new() -> Self {
        Heap(Grow::new())
    }

    fn key(&self, i: usize) -> Option<T::Key> {
        // SAFETY: an item in the heap is live.
        self.0.as_slice().get(i).map(|t| unsafe { T::key(*t) })
    }

    /// The item with the least key, and the key.
    pub(crate) fn first(&self) -> Option<(*mut T, T::Key)> {
        Some((*self.0.as_slice().first()?, self.key(0)?))
    }

    /// Writes `t` at place `i`.
    fn put(&mut self, i: usize, t: *mut T) {
        if let Some(slot) = self.0.as_mut_slice().get_mut(i) {
            *slot = t;
            // SAFETY: as in `key`.
            unsafe { *T::place(t) = i };
        }
    }

    fn swap(&mut self, i: usize, j: usize) {
        let s = self.0.as_slice();
        if let (Some(&a), Some(&b)) = (s.get(i), s.get(j)) {
            self.put(i, b);
            self.put(j, a);
        }
    }

    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let above = (i - 1) / 2;
            if self.key(above) <= self.key(i) {
                return;
            }
            self.swap(i, above);
            i = above;
        }
    }

    fn down(&mut self, mut i: usize) {
        loop {
            let mut least = i;
            for below in [2 * i + 1, 2 * i + 2] {
                if self.key(below).is_some_and(|k| Some(k) < self.key(least)) {
                    least = below;
                }
            }
            if least == i {
                return;
            }
            self.swap(i, least);
            i = least;
        }
    }

    /// Adds live item `t`, in no heap.
    pub(crate) fn insert(&mut self, t: *mut T) {
        let at = self.0.len();
        self.0.push(t);
        self.put(at, t);
        self.up(at);
    }

    /// Takes live item `t` out; whether it was in the heap.
    pub(crate) fn remove(&mut self, t: *mut T) -> bool {
        // SAFETY: the caller's live item.
        let at = unsafe { core::mem::replace(&mut *T::place(t), NOWHERE) };
        if at == NOWHERE {
            return false;
        }
        if let Some(last) = self.0.pop()
            && last != t
        {
            self.put(at, last);
            self.up(at);
            self.down(at);
        }
        true
    }

    /// Frees the heap's own block; no item is left in it.
    pub(crate) fn free(&mut self) {
        self.0.free();
    }
}

/// The lists of one scheduler. It stays at its address once a node is on
/// it.
pub(crate) struct Board {
    live: Live,
    /// The workers' lanes, the last to join first.
    lanes: *mut Lane,
    /// The lane that a worker looks after for another ([`Board::act_on`]), or
    /// null: its own.
    acting: *mut Lane,
    /// The one lane of a unit test's board.
    #[cfg(test)]
    only: Lane,
    timed: Heap<Node>,
    order: Order,
    /// The ready tasks with their ids, in id order, under [`Order::Drawn`].
    drawn: Grow<(u64, *mut Node)>,
    /// How many tasks are parked on the host.
    hosts: usize,
    /// Whether the program ever waited on the host or the clock.
    timely: bool,
}

impl Board {
    pub(crate) const fn new(order: Order) -> Board {
        Board {
            live: Live::new(),
            lanes: null_mut(),
            acting: null_mut(),
            #[cfg(test)]
            only: Lane::new(),
            timed: Heap::new(),
            order,
            drawn: Grow::new(),
            hosts: 0,
            timely: false,
        }
    }

    pub(crate) fn order(&self) -> Order {
        self.order
    }

    /// The lane that the calls below use: the calling worker's own, but
    /// within [`Board::act_on`].
    #[inline]
    fn lane(&self) -> *mut Lane {
        if !self.acting.is_null() {
            return self.acting;
        }
        #[cfg(test)]
        return (&raw const self.only).cast_mut();
        #[cfg(not(test))]
        crate::worker::worker().lane.get()
    }

    /// Lets the calling worker use its lane `l`, which lasts and is on no
    /// board.
    pub(crate) fn join(&mut self, l: *mut Lane) {
        // SAFETY: the caller's.
        unsafe { (*l).next = self.lanes };
        self.lanes = l;
    }

    /// The lanes.
    pub(crate) fn lanes(&self) -> impl Iterator<Item = *mut Lane> + use<> {
        let mut at = self.lanes;
        #[cfg(test)]
        let only = Some((&raw const self.only).cast_mut());
        #[cfg(not(test))]
        let only = None;
        only.into_iter().chain(core::iter::from_fn(move || {
            let l = at;
            if l.is_null() {
                return None;
            }
            // SAFETY: a lane that joined lasts.
            at = unsafe { (*l).next };
            Some(l)
        }))
    }

    /// The calls below use lane `l` until this is called with null.
    pub(crate) fn act_on(&mut self, l: *mut Lane) {
        self.acting = l;
    }

    /// Whether the lane in use has neither a candidate nor a ready task.
    pub(crate) fn is_quiet(&self) -> bool {
        // SAFETY: a lane lasts, and its board's holder alone uses it.
        unsafe { (*self.lane()).is_empty() }
    }

    /// Lists `n`, whose id is above every listed one's, as live.
    pub(crate) fn add(&mut self, n: *mut Node) {
        // SAFETY: the caller's live node.
        unsafe {
            (*n).board = self;
            (*n).one.node = n;
        }
        self.live.add(n);
    }

    /// Unlists `n`, the running task, which ended: it is in no other list.
    pub(crate) fn end(&mut self, n: *mut Node) {
        self.live.remove(n);
        // SAFETY: a live node, whose links are in no list.
        unsafe {
            if !(*n).several.is_null() {
                crate::sys::free_raw((*n).several.cast());
            }
            (*n).several = null_mut();
            (*n).room = 0;
        }
    }

    /// Whether nothing here reaches `n`, which [`Board::end`] unlisted, so
    /// its record may be freed: a debug build asks before it is.
    pub(crate) fn forgot(&self, n: *mut Node) -> bool {
        // SAFETY: the caller's live node.
        let alone = unsafe { !(*n).queued && (*n).heap_at == NOWHERE && (*n).one.list.is_null() };
        alone
            // SAFETY: a lane lasts.
            && self.lanes().all(|l| unsafe { (*l).aside } != n)
            && self.live().all(|l| l != n)
            && self.all_ready().all(|r| r != n)
    }

    /// How many tasks are live.
    pub(crate) fn live_len(&self) -> usize {
        self.live.len()
    }

    /// The live tasks, in id order.
    pub(crate) fn live(&self) -> impl Iterator<Item = *mut Node> + use<> {
        self.live.iter()
    }

    /// Whether a task is parked on the host.
    pub(crate) fn host_waits(&self) -> bool {
        self.hosts > 0
    }

    /// The program waits on the clock: a task sleeps, or a timer pends.
    pub(crate) fn clocked(&mut self) {
        self.timely = true;
    }

    /// Whether a task may be waiting on the host or the clock, or be ready
    /// since such a wait ended, so that a decision may not be put off
    /// long (BK-112). It never goes back to false.
    pub(crate) fn timely(&self) -> bool {
        self.timely
    }

    /// The running task `n` parks, linked to what it waits for, on the
    /// host when `host`. It is a candidate at once, so a wait that can
    /// already end is not missed.
    pub(crate) fn park(&mut self, n: *mut Node, host: bool) {
        // SAFETY: a listed node is live.
        unsafe { (*n).host = host };
        self.hosts += usize::from(host);
        self.timely |= host;
        self.queue(n);
    }

    /// Live task `n` is a candidate.
    fn queue(&mut self, n: *mut Node) {
        // SAFETY: a lane lasts.
        unsafe { (*self.lane()).queue.push(n) };
    }

    /// Puts `n`, which waits for nothing, into the ready set.
    pub(crate) fn go(&mut self, n: *mut Node) {
        match self.order {
            Order::Drawn => {
                let ready = &mut self.drawn;
                // SAFETY: a listed node is live.
                let id = unsafe { (*n).id };
                let at = ready.as_slice().partition_point(|r| r.0 < id);
                ready.push((id, n));
                if let Some(tail) = ready.as_mut_slice().get_mut(at..) {
                    tail.rotate_right(1);
                }
            }
            // SAFETY: a lane lasts.
            Order::Oldest => unsafe { (*self.lane()).line.push(n) },
        }
    }

    /// The running task `n` gives up its turn. It is ready, but joins the
    /// set only at [`Board::rejoin`], behind the tasks it has just woken.
    pub(crate) fn step_aside(&mut self, n: *mut Node) {
        // SAFETY: a lane lasts.
        unsafe { (*self.lane()).aside = n };
    }

    /// The task that stepped aside, if one did, joins the ready set.
    pub(crate) fn rejoin(&mut self) {
        // SAFETY: a lane lasts.
        let n = unsafe { core::mem::replace(&mut (*self.lane()).aside, null_mut()) };
        if !n.is_null() {
            self.go(n);
        }
    }

    /// Parked task `n` can go on: it leaves the heap for the ready set. What
    /// it was woken for is kept for it until [`Board::take`] (BK-115).
    pub(crate) fn wake(&mut self, n: *mut Node) {
        // SAFETY: a listed node is live, and so is what it waits for.
        unsafe {
            Node::keep(n);
            self.hosts -= usize::from(core::mem::replace(&mut (*n).host, false));
        }
        self.timed.remove(n);
        self.go(n);
    }

    /// Whoever next judges the candidates of the lane in use judges every live
    /// task, so those that can go on are ready in that lane.
    pub(crate) fn rescan(&mut self) {
        // SAFETY: a lane lasts.
        unsafe { (*self.lane()).rescan = true };
    }

    /// Whether a lane has yet to judge every live task.
    pub(crate) fn rescans(&self) -> bool {
        // SAFETY: a lane lasts.
        self.lanes().any(|l| unsafe { (*l).rescan })
    }

    /// Queues each task whose instant came at or before `now`, which
    /// leaves the heap whether or not its wait can then end: a deadline
    /// that passed is not waited for again (TK-4).
    pub(crate) fn queue_due(&mut self, now: i64) {
        while let Some((n, (due, _))) = self.timed.first()
            && due <= now
        {
            self.timed.remove(n);
            self.queue(n);
        }
    }

    /// The next task to judge, taken off the queue; none once nothing is
    /// queued and no rescan is due.
    pub(crate) fn candidate(&mut self) -> Option<*mut Node> {
        let l = self.lane();
        // SAFETY: a lane lasts.
        if unsafe { core::mem::replace(&mut (*l).rescan, false) } {
            for n in self.live() {
                self.queue(n);
            }
        }
        // SAFETY: as above.
        unsafe { (*l).queue.pop() }
    }

    /// Whether `n` is a candidate that nobody has judged yet.
    pub(crate) fn is_queued(n: *mut Node) -> bool {
        // SAFETY: the caller's live node.
        unsafe { (*n).queued }
    }

    /// When the heap makes `n` a candidate, if it is there.
    pub(crate) fn due(n: *mut Node) -> Option<i64> {
        // SAFETY: the caller's live node.
        unsafe { ((*n).heap_at != NOWHERE).then_some((*n).due) }
    }

    /// Has the clock make parked task `n` a candidate at `due`; one with
    /// an instant keeps it.
    pub(crate) fn wake_at(&mut self, n: *mut Node, due: i64) {
        // SAFETY: a listed node is live.
        unsafe {
            if (*n).heap_at == NOWHERE {
                (*n).due = due;
                self.timed.insert(n);
            }
        }
        self.timely = true;
    }

    /// The earliest instant the clock wakes a parked task at.
    pub(crate) fn next_due(&self) -> Option<i64> {
        self.timed.first().map(|(_, (due, _))| due)
    }

    /// How many tasks are ready.
    pub(crate) fn ready_len(&self) -> usize {
        match self.order {
            Order::Drawn => self.drawn.len(),
            // SAFETY: a lane lasts.
            Order::Oldest => unsafe { (*self.lane()).line.len },
        }
    }

    /// How many live tasks are ready in all lanes: a worker's part in a
    /// `par_map` is none, and one that stepped aside is ready.
    pub(crate) fn all_ready_len(&self) -> usize {
        // SAFETY: a listed node is live.
        let task = |n: &*mut Node| unsafe { !(**n).board.is_null() };
        // SAFETY: a lane lasts.
        let aside = self.lanes().map(|l| unsafe { (*l).aside });
        let aside = aside.filter(|n| !n.is_null());
        self.all_ready().chain(aside).filter(task).count()
    }

    /// The ready tasks of all lanes.
    fn all_ready(&self) -> impl Iterator<Item = *mut Node> {
        let drawn = self.drawn.as_slice().iter().map(|r| r.1);
        // SAFETY: a lane lasts.
        drawn.chain(
            self.lanes()
                .flat_map(|l| Self::lined(unsafe { &(*l).line })),
        )
    }

    /// The ready tasks, in order.
    fn ready_nodes(&self) -> impl Iterator<Item = *mut Node> {
        let drawn = self.drawn.as_slice().iter().map(|r| r.1);
        // SAFETY: a lane lasts.
        drawn.chain(Self::lined(unsafe { &(*self.lane()).line }))
    }

    /// The tasks of `line`, in order.
    fn lined(line: &Line) -> impl Iterator<Item = *mut Node> + use<> {
        let mut at = line.first;
        core::iter::from_fn(move || {
            let n = at;
            if n.is_null() {
                return None;
            }
            // SAFETY: a listed node is live.
            at = unsafe { (*n).next_ready };
            Some(n)
        })
    }

    /// The ready tasks' ids, in order.
    pub(crate) fn ready_ids(&self) -> impl Iterator<Item = u64> {
        // SAFETY: a listed node is live.
        self.ready_nodes().map(|n| unsafe { (*n).id })
    }

    /// Ready task `k`, as a decision names it: in id order, or 0 for the
    /// one ready longest, the only one [`Order::Oldest`] gives.
    pub(crate) fn ready_at(&self, k: usize) -> Option<*mut Node> {
        match self.order {
            Order::Drawn => self.drawn.as_slice().get(k).map(|r| r.1),
            Order::Oldest => {
                // SAFETY: a lane lasts.
                let first = unsafe { (*self.lane()).line.first };
                (k == 0 && !first.is_null()).then_some(first)
            }
        }
    }

    /// Takes ready task `k`, as [`Board::ready_at`] names it, out of the
    /// set, to run, and out of every list it waited in.
    pub(crate) fn take(&mut self, k: usize) {
        if let Some(n) = self.ready_at(k) {
            // SAFETY: a listed node is live, and its call still holds what
            // it waited for, until it runs.
            unsafe { Node::leave(n) };
        }
        match self.order {
            Order::Drawn => {
                if let Some(tail) = self.drawn.as_mut_slice().get_mut(k..)
                    && !tail.is_empty()
                {
                    tail.rotate_left(1);
                    self.drawn.pop();
                }
            }
            Order::Oldest => {
                if k == 0 {
                    // SAFETY: a lane lasts.
                    unsafe { (*self.lane()).line.shift() };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board with a live, running node per id below `n`.
    fn board(n: u64) -> (Box<Board>, Vec<*mut Node>) {
        ordered(Order::Drawn, n)
    }

    fn ordered(order: Order, n: u64) -> (Box<Board>, Vec<*mut Node>) {
        let mut b = Box::new(Board::new(order));
        let nodes: Vec<*mut Node> = (0..n)
            .map(|id| Box::into_raw(Box::new(Node::new(id))))
            .collect();
        for n in &nodes {
            b.add(*n);
        }
        (b, nodes)
    }

    fn id(n: *mut Node) -> u64 {
        // SAFETY: the tests never free a node.
        unsafe { (*n).id }
    }

    /// The candidates' ids, in id order, the queue left empty.
    fn candidates(b: &mut Board) -> Vec<u64> {
        let mut ids: Vec<u64> = std::iter::from_fn(|| b.candidate()).map(id).collect();
        ids.sort_unstable();
        ids
    }

    fn ready(b: &Board) -> Vec<u64> {
        b.ready_ids().collect()
    }

    #[test]
    fn the_ready_set_keeps_id_order_and_gives_the_k_th() {
        let (mut b, n) = board(5);
        for i in [3, 0, 4, 1] {
            b.go(n[i]);
        }
        assert_eq!(ready(&b), [0, 1, 3, 4]);
        assert_eq!(b.ready_at(2).map(id), Some(3));
        b.take(2);
        assert_eq!(ready(&b), [0, 1, 4]);
        b.take(2);
        b.take(0);
        assert_eq!(ready(&b), [1]);
        b.take(1);
        assert_eq!(ready(&b), [1], "past the end takes nothing");
        assert_eq!(b.ready_at(1), None);
    }

    #[test]
    fn the_oldest_order_gives_the_tasks_as_they_became_ready() {
        let (mut b, n) = ordered(Order::Oldest, 5);
        for i in [3, 0, 4] {
            b.go(n[i]);
        }
        assert_eq!((ready(&b), b.ready_len()), (vec![3, 0, 4], 3));
        assert_eq!(b.ready_at(0).map(id), Some(3));
        b.take(0);
        // One that ran goes to the back, once the set emptied too.
        b.go(n[3]);
        assert_eq!(ready(&b), [0, 4, 3]);
        for left in [2, 1, 0, 0] {
            b.take(0);
            assert_eq!(b.ready_len(), left);
        }
        assert_eq!(b.ready_at(0), None);
        b.go(n[2]);
        b.go(n[1]);
        assert_eq!(ready(&b), [2, 1]);
    }

    #[test]
    fn a_task_that_steps_aside_is_ready_once_it_rejoins_the_back() {
        let (mut b, n) = ordered(Order::Oldest, 3);
        b.step_aside(n[0]);
        b.go(n[2]);
        assert_eq!(ready(&b), [2]);
        b.rejoin();
        b.rejoin();
        assert_eq!(ready(&b), [2, 0], "once");
    }

    /// Another worker's lane on `b`.
    fn other(b: &mut Board) -> *mut Lane {
        let l = Box::into_raw(Box::new(Lane::new()));
        b.join(l);
        l
    }

    #[test]
    fn what_is_woken_goes_to_the_lane_in_use() {
        let (mut b, n) = ordered(Order::Oldest, 4);
        let theirs = other(&mut b);
        b.go(n[0]);
        b.act_on(theirs);
        let list = Waiters::new();
        // SAFETY: the test never frees a node, and the list outlives the wait.
        unsafe { Node::wait_on(n[1], (&raw const list).cast_mut()) };
        list.wake();
        assert_eq!(b.candidate(), Some(n[1]));
        b.wake(n[1]);
        assert_eq!(ready(&b), [1]);
        b.act_on(null_mut());
        assert_eq!((ready(&b), b.all_ready_len()), (vec![0], 2));
        assert_eq!(b.candidate(), None, "it was queued in the other");
        assert!(!b.forgot(n[1]), "it stands in the other");
        // The part of a `par_map` stands in a line, and is no task.
        let part = Box::into_raw(Box::new(Node::new(0)));
        b.go(part);
        assert_eq!((b.ready_len(), b.all_ready_len()), (2, 2));
        // Nor is one that gave up its turn.
        let part = Box::into_raw(Box::new(Node::new(0)));
        b.step_aside(part);
        assert_eq!(b.all_ready_len(), 2);
    }

    #[test]
    fn what_a_cancellation_ends_is_judged_in_the_lane_of_its_worker() {
        let (mut b, n) = ordered(Order::Oldest, 2);
        let theirs = other(&mut b);
        b.act_on(theirs);
        b.rescan();
        assert!(!b.is_quiet(), "its worker leaves something to look after");
        b.act_on(null_mut());
        assert!(b.is_quiet() && b.rescans());
        assert_eq!(b.candidate(), None, "it is the other's");
        b.act_on(theirs);
        assert_eq!(candidates(&mut b), [0, 1]);
        assert!(b.is_quiet() && !b.rescans());
        for n in n {
            b.end(n);
        }
    }

    #[test]
    fn a_task_is_old_once_marked_until_it_is_taken() {
        let (mut b, n) = ordered(Order::Oldest, 3);
        let l = b.lanes().next().unwrap();
        // SAFETY: the board's one lane.
        let old = |mark: bool| unsafe {
            if mark {
                (*l).mark();
            }
            (*l).has_old()
        };
        assert!(!old(true), "nothing is ready");
        b.go(n[0]);
        b.go(n[1]);
        assert!(!old(false), "ready since the last look");
        assert!(old(true));
        b.go(n[2]);
        b.take(0);
        assert!(old(false), "the second was there too");
        b.take(0);
        assert!(!old(false), "the third came later");
        assert_eq!(b.ready_len(), 1);
    }

    /// Parked `n` can go on, and runs.
    fn runs(b: &mut Board, n: *mut Node) {
        b.wake(n);
        let k = ready(b).iter().position(|r| *r == id(n)).unwrap();
        b.take(k);
    }

    #[test]
    fn candidates_and_waiters_keep_the_order_they_came_in() {
        let (mut b, n) = ordered(Order::Oldest, 5);
        let judged =
            |b: &mut Board| -> Vec<u64> { std::iter::from_fn(|| b.candidate()).map(id).collect() };
        let list = Box::into_raw(Box::new(Waiters::new()));
        for i in [3, 0, 4, 2] {
            // SAFETY: live nodes in no list, and a list never freed.
            unsafe { Node::wait_on(n[i], list) };
            b.park(n[i], false);
        }
        assert_eq!(judged(&mut b), [3, 0, 4, 2]);
        // SAFETY: as above.
        let wake = || unsafe { (*list).wake() };
        // The last leaves, then the first, and each comes back behind.
        for i in [2, 3] {
            runs(&mut b, n[i]);
            // SAFETY: as above.
            unsafe { Node::wait_on(n[i], list) };
        }
        b.park(n[1], false);
        wake();
        assert_eq!(judged(&mut b), [1, 0, 4, 2, 3]);
        assert_eq!(judged(&mut b), []);
        runs(&mut b, n[0]);
        wake();
        assert_eq!(judged(&mut b), [4, 2, 3], "the queue starts over");
        for i in [4, 2] {
            runs(&mut b, n[i]);
        }
        // SAFETY: as above.
        let any = || unsafe { (*list).any() };
        // What a task is woken for is its own until it runs.
        // SAFETY: as above.
        unsafe { Node::grant_one(n[3], true) };
        b.wake(n[3]);
        assert!(any());
        b.take(0);
        assert!(!any());
        // Woken for something else, it leaves at once.
        // SAFETY: as above.
        unsafe { Node::wait_on(n[3], list) };
        b.park(n[3], false);
        b.wake(n[3]);
        assert!(!any());
    }

    #[test]
    fn tasks_due_at_one_instant_are_judged_by_id() {
        let (mut b, n) = ordered(Order::Oldest, 5);
        for i in [4, 1, 3, 0, 2] {
            b.wake_at(n[i], if i == 3 { 5 } else { 9 });
        }
        b.queue_due(9);
        let judged: Vec<u64> = std::iter::from_fn(|| b.candidate()).map(id).collect();
        assert_eq!(judged, [3, 0, 1, 2, 4]);
    }

    #[test]
    fn a_wake_queues_every_waiter_once_and_leaves_them_linked() {
        let (mut b, n) = board(4);
        let list = Box::into_raw(Box::new(Waiters::new()));
        for n in &n[..3] {
            // SAFETY: live nodes in no list, and a list never freed.
            unsafe { Node::wait_on(*n, list) };
            b.park(*n, false);
        }
        assert_eq!(candidates(&mut b), [0, 1, 2], "a park queues itself");
        // SAFETY: as above.
        let list = unsafe { &*list };
        list.wake();
        list.wake();
        assert_eq!(candidates(&mut b), [0, 1, 2], "each once");
        // The one in the middle goes on; the others still wait.
        runs(&mut b, n[1]);
        list.wake();
        assert_eq!(candidates(&mut b), [0, 2]);
        b.wake(n[2]);
        b.wake(n[0]);
        assert_eq!(ready(&b), [0, 2]);
        b.take(0);
        b.take(0);
        list.wake();
        assert_eq!(candidates(&mut b), [], "each left as it ran");
    }

    #[test]
    fn a_wake_of_the_first_few_reaches_no_others() {
        let (mut b, n) = ordered(Order::Oldest, 5);
        let list = Box::into_raw(Box::new(Waiters::new()));
        // Task 0 waits twice in the one list, so it is ahead twice.
        // SAFETY: live nodes in no list, and a list never freed.
        unsafe {
            Node::wait_on_each(n[0], 2, |_| list);
            for n in &n[1..] {
                Node::wait_on(*n, list);
            }
        }
        let woken = |b: &mut Board, most| {
            // SAFETY: as above.
            unsafe { (*list).wake_first(most) };
            candidates(b)
        };
        assert_eq!(woken(&mut b, 0), []);
        assert_eq!(woken(&mut b, 2), [0]);
        assert_eq!(woken(&mut b, 4), [0, 1, 2]);
        // SAFETY: as above.
        let among = |i: usize, most| unsafe { Node::among(n[i], most) };
        // SAFETY: as above.
        let each = |i, most| unsafe { Node::among_each(n[0], i, most) };
        assert!(each(0, 1) && each(1, 1), "its own link is not ahead of it");
        assert!(!each(0, 0));
        assert!(!among(1, 2) && among(1, 3));
        assert!(!among(4, 5) && among(4, 6) && among(4, usize::MAX));
        runs(&mut b, n[0]);
        assert!(among(1, 1) && !among(4, 3) && among(4, 4));
    }

    #[test]
    fn a_kept_arm_is_known_until_the_next_wait() {
        let (mut b, n) = ordered(Order::Oldest, 1);
        let list = Box::into_raw(Box::new(Waiters::new()));
        // SAFETY: a live node in no list, and a list never freed.
        let wait = || unsafe { Node::wait_on_each(n[0], 2, |_| list) };
        // SAFETY: it waits, or last waited, on two.
        let kept = || unsafe { [Node::granted(n[0], 0), Node::granted(n[0], 1)] };
        wait();
        // SAFETY: as above.
        unsafe { Node::grant(n[0], 1, true) };
        runs(&mut b, n[0]);
        assert_eq!(kept(), [false, true]);
        wait();
        assert_eq!(kept(), [false, false]);
    }

    #[test]
    fn a_program_that_ever_waited_on_the_host_or_the_clock_stays_timely() {
        let waits: [fn(&mut Board, *mut Node); 3] = [
            |b, n| b.park(n, true),
            |b, n| b.wake_at(n, 5),
            |b, _| b.clocked(),
        ];
        for wait in waits {
            let (mut b, n) = ordered(Order::Oldest, 1);
            b.park(n[0], false);
            b.wake(n[0]);
            b.take(0);
            assert!(!b.timely(), "a wait for another task is neither");
            wait(&mut b, n[0]);
            b.wake(n[0]);
            assert!(b.timely(), "it is ready, and must run soon");
            b.take(0);
            assert!(b.timely());
        }
    }

    #[test]
    fn a_wait_on_several_lists_leaves_them_all_and_reuses_its_links() {
        let (mut b, n) = board(2);
        let lists: Vec<*mut Waiters> = (0..3)
            .map(|_| Box::into_raw(Box::new(Waiters::new())))
            .collect();
        let wake = |i: usize| {
            // SAFETY: a list never freed.
            unsafe { (*lists[i]).wake() }
        };
        let (made, live) = crate::sys::counts();
        // Two arms first, so that three need a bigger block of links.
        for (round, arms) in [2, 3, 3, 2].into_iter().enumerate() {
            // The same list may be waited on twice.
            let on = [0, 2, 0];
            // SAFETY: a live node in no list.
            unsafe { Node::wait_on_each(n[1], arms, |i| lists[on[i]]) };
            b.park(n[1], false);
            assert_eq!(candidates(&mut b), [1]);
            wake(1);
            assert_eq!(candidates(&mut b), [], "round {round}");
            wake(0);
            wake(2);
            assert_eq!(candidates(&mut b), [1], "round {round}");
            runs(&mut b, n[1]);
            wake(0);
            wake(2);
            assert_eq!(candidates(&mut b), [], "round {round}");
        }
        // Two blocks of links, the first freed, and one of the ready set.
        let now = crate::sys::counts();
        assert_eq!((now.0 - made, now.1 - live), (3, 2));
        b.end(n[1]);
        assert_eq!(crate::sys::counts().1 - live, 1, "the links go with it");
        assert_eq!(b.live().map(id).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn the_heap_gives_the_earliest_and_lets_any_be_taken_out() {
        let due = [50, 20, 90, 20, 70, 10, 60, 30];
        let (mut b, n) = board(8);
        for (i, d) in due.iter().enumerate() {
            b.wake_at(n[i], *d);
        }
        b.wake_at(n[2], 1);
        assert_eq!(b.next_due(), Some(10), "a task with an instant keeps it");
        // The first, one in the middle and the last leave.
        for i in [5, 4, 7] {
            b.wake(n[i]);
        }
        assert_eq!(b.next_due(), Some(20));
        b.queue_due(19);
        assert_eq!(candidates(&mut b), []);
        b.queue_due(20);
        assert_eq!(candidates(&mut b), [1, 3]);
        assert_eq!(b.next_due(), Some(50));
        b.queue_due(60);
        assert_eq!(candidates(&mut b), [0, 6]);
        // Out of the heap, a task can be given a new instant.
        b.wake_at(n[0], 80);
        assert_eq!(b.next_due(), Some(80));
        b.queue_due(i64::MAX);
        assert_eq!(candidates(&mut b), [0, 2]);
        assert_eq!(b.next_due(), None);
    }

    #[test]
    fn a_chain_keeps_the_order_as_any_leaves_and_lets_the_given_one_go() {
        let (b, n) = board(5);
        let mut g = Siblings::new();
        for i in [0, 1, 3, 4] {
            g.add(n[i]);
        }
        let ids = |g: &Siblings| g.iter().map(id).collect::<Vec<_>>();
        // The middle, the first and the last leave; one comes back.
        g.remove(n[1]);
        assert_eq!((ids(&g), g.len()), (vec![0, 3, 4], 3));
        g.remove(n[0]);
        g.remove(n[4]);
        g.add(n[1]);
        g.add(n[0]);
        assert_eq!((ids(&g), g.len()), (vec![3, 1, 0], 3));
        for x in g.iter() {
            g.remove(x);
        }
        assert_eq!((ids(&g), g.len()), (vec![], 0));
        assert_eq!(b.live().count(), 5, "another chain is not touched");
    }

    #[test]
    fn a_board_forgets_a_task_once_nothing_names_it() {
        for order in [Order::Drawn, Order::Oldest] {
            let (mut b, n) = ordered(order, 2);
            assert!(!b.forgot(n[1]), "live");
            b.end(n[1]);
            assert!(b.forgot(n[1]));
            b.wake_at(n[1], 5);
            assert!(!b.forgot(n[1]), "in the heap");
            b.queue_due(5);
            assert!(!b.forgot(n[1]), "a candidate");
            assert_eq!(candidates(&mut b), [1]);
            b.step_aside(n[1]);
            assert!(!b.forgot(n[1]), "aside");
            b.rejoin();
            assert!(!b.forgot(n[1]), "ready, {order:?}");
            b.take(0);
            assert!(b.forgot(n[1]));
        }
    }

    #[test]
    fn the_last_representable_instant_is_one_to_wait_for() {
        let (mut b, n) = board(1);
        b.wake_at(n[0], i64::MAX);
        assert_eq!(b.next_due(), Some(i64::MAX));
    }

    #[test]
    fn a_rescan_queues_every_live_task_once() {
        let (mut b, n) = board(4);
        b.end(n[1]);
        b.park(n[2], false);
        b.rescan();
        assert_eq!(candidates(&mut b), [0, 2, 3]);
        assert_eq!(candidates(&mut b), []);
        for i in [0, 3, 2] {
            b.end(n[i]);
        }
        assert_eq!((b.live_len(), b.live().count()), (0, 0));
    }

    #[test]
    fn host_waits_counts_the_tasks_parked_on_the_host() {
        let (mut b, n) = board(3);
        b.park(n[0], true);
        b.park(n[1], false);
        b.park(n[2], true);
        b.wake(n[1]);
        b.wake(n[0]);
        assert!(b.host_waits());
        b.wake(n[2]);
        assert!(!b.host_waits());
    }
}
