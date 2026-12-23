//! The lists a scheduling decision works from (DOC-SPEC 11, Scheduling;
//! design 926), so that it costs the same however many tasks are parked:
//! the live tasks, the ready ones in id order, the *candidates* a decision
//! judges, and the parked tasks a clock instant may wake.
//!
//! A task is its [`Node`] here. What a parked task waits for keeps a
//! [`Waiters`] list, which the task joins with a [`Link`] of its own. An
//! event never makes a task ready: [`Waiters::wake`] queues the tasks in
//! the list as candidates, and the next decision judges each. Links and
//! nodes live in the task's record, so an event names its waiters at no
//! cost, and a park allocates nothing.
//!
//! The one worker uses all of this. A node stays at its address, and in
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
    node: *mut Node,
}

impl Link {
    const fn new(node: *mut Node) -> Link {
        Link {
            prev: null_mut(),
            next: null_mut(),
            list: null_mut(),
            node,
        }
    }

    /// Puts `l`, in no list, into `list`.
    ///
    /// # Safety
    /// Both live, and stay at their addresses until `l` leaves.
    unsafe fn join(l: *mut Link, list: *mut Waiters) {
        // SAFETY: the caller's; a listed link is live.
        unsafe {
            let first = (*list).first;
            (*l).list = list;
            (*l).prev = null_mut();
            (*l).next = first;
            if !first.is_null() {
                (*first).prev = l;
            }
            (*list).first = l;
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
            let (prev, next) = ((*l).prev, (*l).next);
            if prev.is_null() {
                (*list).first = next;
            } else {
                (*prev).next = next;
            }
            if !next.is_null() {
                (*next).prev = prev;
            }
        }
    }
}

/// The tasks parked on one thing: a channel's receivers, a task's joiner,
/// the readers of a socket. It stays at its address while any is linked.
pub(crate) struct Waiters {
    first: *mut Link,
}

impl Waiters {
    pub(crate) const fn new() -> Waiters {
        Waiters { first: null_mut() }
    }

    /// Queues every task in the list, not one: each whose wait can end is
    /// ready at the next decision, which draws among them (TK-2). They
    /// stay in the list until made ready.
    pub(crate) fn wake(&self) {
        let _mine = crate::races::mine();
        let mut l = self.first;
        while !l.is_null() {
            // SAFETY: a listed link, its node and the node's queue are
            // live.
            unsafe {
                let n = (*l).node;
                (*(*n).queue).push(n);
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
    /// The task's id: the order the ready set and a trace keep.
    pub(crate) id: u64,
    /// The candidates of the board it is on.
    queue: *mut Queue,
    queued: bool,
    next_queued: *mut Node,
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
            queue: null_mut(),
            queued: false,
            next_queued: null_mut(),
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
    /// `n` is on a board and in no list; `list` lives until `n` is made
    /// ready.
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

/// The candidates: tasks the next decision judges, each queued once. The
/// order they are judged in shows nowhere, so the last queued is first.
struct Queue {
    first: *mut Node,
}

impl Queue {
    fn push(&mut self, n: *mut Node) {
        // SAFETY: a node on this queue's board is live.
        unsafe {
            if !core::mem::replace(&mut (*n).queued, true) {
                (*n).next_queued = self.first;
                self.first = n;
            }
        }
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

impl Timed for Node {
    type Key = i64;

    unsafe fn key(t: *mut Node) -> i64 {
        // SAFETY: the caller's.
        unsafe { (*t).due }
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
    queue: Queue,
    /// A cancellation, or a broken poller, may have ended any wait: the
    /// next decision judges every live task.
    rescan: bool,
    timed: Heap<Node>,
    /// The ready tasks with their ids, in id order.
    ready: Grow<(u64, *mut Node)>,
    /// How many tasks are parked on the host.
    hosts: usize,
}

impl Board {
    pub(crate) const fn new() -> Board {
        Board {
            live: Live::new(),
            queue: Queue { first: null_mut() },
            rescan: false,
            timed: Heap::new(),
            ready: Grow::new(),
            hosts: 0,
        }
    }

    /// Lists `n`, whose id is above every listed one's, as live.
    pub(crate) fn add(&mut self, n: *mut Node) {
        // SAFETY: the caller's live node.
        unsafe {
            (*n).queue = &raw mut self.queue;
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
        alone && self.live().all(|l| l != n) && self.ready.as_slice().iter().all(|r| r.1 != n)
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

    /// The running task `n` parks, linked to what it waits for, on the
    /// host when `host`. It is a candidate at once, so a wait that can
    /// already end is not missed.
    pub(crate) fn park(&mut self, n: *mut Node, host: bool) {
        // SAFETY: a listed node is live.
        unsafe { (*n).host = host };
        self.hosts += usize::from(host);
        self.queue.push(n);
    }

    /// Puts `n`, which waits for nothing, into the ready set.
    pub(crate) fn go(&mut self, n: *mut Node) {
        // SAFETY: a listed node is live.
        let id = unsafe { (*n).id };
        let at = self.ready.as_slice().partition_point(|r| r.0 < id);
        self.ready.push((id, n));
        if let Some(tail) = self.ready.as_mut_slice().get_mut(at..) {
            tail.rotate_right(1);
        }
    }

    /// Parked task `n` can go on: it leaves every list it waits in, the
    /// heap too, for the ready set.
    pub(crate) fn wake(&mut self, n: *mut Node) {
        // SAFETY: a listed node is live, and what it waits for lives
        // while it waits.
        unsafe {
            Node::leave(n);
            self.hosts -= usize::from(core::mem::replace(&mut (*n).host, false));
        }
        self.timed.remove(n);
        self.go(n);
    }

    /// The next decision judges every live task.
    pub(crate) fn rescan(&mut self) {
        self.rescan = true;
    }

    /// Queues each task whose instant came at or before `now`, which
    /// leaves the heap whether or not its wait can then end: a deadline
    /// that passed is not waited for again (TK-4).
    pub(crate) fn queue_due(&mut self, now: i64) {
        while let Some((n, due)) = self.timed.first()
            && due <= now
        {
            self.timed.remove(n);
            self.queue.push(n);
        }
    }

    /// The next task to judge, taken off the queue; none once nothing is
    /// queued and no rescan is due.
    pub(crate) fn candidate(&mut self) -> Option<*mut Node> {
        if core::mem::replace(&mut self.rescan, false) {
            for n in self.live() {
                self.queue.push(n);
            }
        }
        self.queue.pop()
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
    }

    /// The earliest instant the clock wakes a parked task at.
    pub(crate) fn next_due(&self) -> Option<i64> {
        self.timed.first().map(|f| f.1)
    }

    /// How many tasks are ready.
    pub(crate) fn ready_len(&self) -> usize {
        self.ready.len()
    }

    /// The ready tasks' ids, in order.
    pub(crate) fn ready_ids(&self) -> impl Iterator<Item = u64> {
        self.ready.as_slice().iter().map(|r| r.0)
    }

    /// Ready task `k` in id order.
    pub(crate) fn ready_at(&self, k: usize) -> Option<*mut Node> {
        self.ready.as_slice().get(k).map(|r| r.1)
    }

    /// Takes ready task `k` out of the set, to run.
    pub(crate) fn take(&mut self, k: usize) {
        if let Some(tail) = self.ready.as_mut_slice().get_mut(k..)
            && !tail.is_empty()
        {
            tail.rotate_left(1);
            self.ready.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board with a live, running node per id below `n`.
    fn board(n: u64) -> (Box<Board>, Vec<*mut Node>) {
        let mut b = Box::new(Board::new());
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
        b.wake(n[1]);
        list.wake();
        assert_eq!(candidates(&mut b), [0, 2]);
        b.wake(n[2]);
        b.wake(n[0]);
        list.wake();
        assert_eq!(candidates(&mut b), []);
        assert_eq!(ready(&b), [0, 1, 2]);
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
            b.wake(n[1]);
            wake(0);
            wake(2);
            assert_eq!(candidates(&mut b), [], "round {round}");
            b.take(0);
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
        let (mut b, n) = board(2);
        assert!(!b.forgot(n[1]), "live");
        b.end(n[1]);
        assert!(b.forgot(n[1]));
        b.wake_at(n[1], 5);
        assert!(!b.forgot(n[1]), "in the heap");
        b.queue_due(5);
        assert!(!b.forgot(n[1]), "a candidate");
        assert_eq!(candidates(&mut b), [1]);
        b.go(n[1]);
        assert!(!b.forgot(n[1]), "ready");
        b.take(0);
        assert!(b.forgot(n[1]));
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
