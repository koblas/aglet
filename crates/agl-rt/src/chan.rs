//! Channels, `select`, `Clock.after` timers and `Locked` cells of a
//! compiled program (DOC-SPEC 11 "Channels", "Select", "Timers", "Shared
//! state"; design 711 part 2). Each operation ports `agl run`'s
//! (`agl-interp` `natives/task.rs`, `select.rs`, `sched.rs`) onto
//! [`crate::sched`]: messages are queued, never handed off (BK-36). The
//! scheduler's lock guards a record that more than one task has: an operation
//! looks, takes or parks in one hold, and what it lets go of is released after
//! ([`Left`], [`Gone`]). Under the real `Io` a `send` or
//! `recv` that can complete may keep the turn (BK-112), and each side of a
//! channel is a queue: a message, or a free place, goes to the task that
//! has waited for one longest (BK-115).
//!
//! A channel is a [`Chan`] record; `Sender` and `Receiver` are each a
//! pointer to a counted [`End`] whose copies share it. The record has its
//! own count of references: an end, an entry of the pending-timer heap.
//! A message is `size` bytes copied in and out; the record releases what
//! is left in its buffer when it goes.

use crate::count::{self, Drop};
use crate::list::Retain;
use crate::lock::Word;
use crate::wake::{Heap, NOWHERE, Node, Order, Timed, Waiters};
use crate::{fiber, races, sched, sys};

/// A channel (`agl-interp` `sched.rs` `Chan`). What may end a wait on it
/// changes only here, where each change wakes the tasks it may let go on
/// (design 926).
#[repr(C)]
pub(crate) struct Chan {
    /// In creation order from 0, never reused: what a deadlock report
    /// prints.
    pub(crate) id: u64,
    /// The capacity the program asked for: how many messages may queue.
    cap: usize,
    len: usize,
    head: usize,
    /// Bytes of one message.
    size: usize,
    /// The ring buffer, `room` messages, grown on demand up to `cap`. A
    /// slot with no message is hidden ([`fiber::hide`]).
    buf: *mut u8,
    room: usize,
    closed: bool,
    /// Live `Sender` ends and `Receiver` ends.
    senders: usize,
    receivers: usize,
    /// `Clock.after`'s pending timer: a live sender until it fires (TK-11).
    timer: Option<i64>,
    /// The heap its pending timer is in, which holds the record, and its
    /// place there.
    timers: *mut Heap<Chan>,
    timer_at: usize,
    /// How the tasks waiting on one side share it: each may take what it
    /// finds ([`Order::Drawn`]), or in turn ([`Order::Oldest`]).
    order: Order,
    /// The tasks parked to receive, and to send.
    to_recv: Waiters,
    to_send: Waiters,
    /// The ends and the timer-heap entry that reach the record.
    refs: usize,
    /// Releases one buffered message, given a pointer to it.
    release: Drop,
    /// What hands each queued message over, in a sanitizer build.
    keys: races::Keys,
}

/// A `Sender` or `Receiver`: a counted object its copies share. When its
/// last owner goes, [`agl_rt_end_drop`] takes it off its channel.
#[repr(C)]
pub struct End {
    count: i64,
    chan: *mut Chan,
    sender: bool,
}

/// What a blocked task waits for on channels, beside its state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Wait {
    None,
    Recv(*mut Chan),
    Send(*mut Chan),
    /// The arms of a `select`, `n` of them.
    Select(*const Arm, usize),
    /// A listener's backlog or a connection's pipe (`crate::net`, NS-8).
    Net(crate::sim::net::NetWait, *mut Chan),
    /// Host I/O under the real `Io` (design 844).
    Host(crate::poll::HostWait),
    /// The value of a `Locked`, which another task has out.
    // reason: as below.
    #[cfg_attr(test, allow(dead_code))]
    Cell(*mut Cell),
    /// The helpers of its `par_map`, in [`crate::sched::State::Par`].
    // reason: the unit tests build without the scheduler's entry points.
    #[cfg_attr(test, allow(dead_code))]
    Par(*const crate::par::Parked),
}

/// One live arm of a `select`, as the compiled code lays it out: the end,
/// the scope of its capability, the slot of its message (a `send`) or of
/// what it receives (a `recv`), whether it sends, its status once made: 0
/// done (`Some` for a `recv`), 2 `Err(Closed)`, 3 `None`; and its place
/// among the `select`'s arms as written, which an arm whose guard is
/// false leaves a gap in.
#[repr(C)]
pub struct Arm {
    end: *mut End,
    scope: *mut u8,
    slot: *mut u8,
    send: i32,
    status: i32,
    index: i32,
}

/// A `send` or `recv` that completed; `Err(Cancelled)`; a `send` that
/// gives `Err(Closed)`; a `recv` that gives `None`.
pub(crate) const OK: i32 = 0;
pub(crate) const CANCELLED: i32 = 1;
pub(crate) const CLOSED: i32 = 2;
pub(crate) const NONE: i32 = 3;

/// The messages a channel's buffer has room for when made; it doubles
/// as they queue, up to the channel's capacity.
const FIRST_ROOM: usize = 4;

impl Chan {
    /// A record with no ends and no references yet.
    pub(crate) fn make(id: u64, cap: usize, size: usize, release: Drop) -> *mut Chan {
        let c: *mut Chan = count::new_obj(core::mem::size_of::<Chan>()).cast();
        // Its ends may be other tasks', and a timer may outlive them all.
        count::ledger::to_program(c.cast());
        let cap = cap.max(1);
        let room = cap.min(FIRST_ROOM);
        let buf = sys::alloc(room * size.max(1));
        fiber::hide(buf, room * size);
        // SAFETY: a fresh block the size of a `Chan`.
        unsafe {
            c.write(Chan {
                id,
                cap,
                len: 0,
                head: 0,
                size,
                buf,
                room,
                closed: false,
                senders: 0,
                receivers: 0,
                timer: None,
                timers: core::ptr::null_mut(),
                timer_at: NOWHERE,
                order: Order::of_program(),
                to_recv: Waiters::new(),
                to_send: Waiters::new(),
                refs: 0,
                release,
                keys: races::Keys::new(),
            });
        }
        c
    }

    /// Whether nothing more can come: no `Sender` and no pending timer.
    pub(crate) fn no_sender(&self) -> bool {
        self.senders == 0 && self.timer.is_none()
    }

    /// Whether no `Receiver` is left.
    pub(crate) fn no_receiver(&self) -> bool {
        self.receivers == 0
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// When its pending timer fires, if it has one that can still be
    /// seen: a debug build's check of the heap.
    // reason: the one caller is in a debug build's runtime.
    #[cfg_attr(not(agl_audit), allow(dead_code))]
    pub(crate) fn seen_timer(&self) -> Option<i64> {
        self.timer.filter(|_| self.receivers > 0)
    }

    /// `Sender.close`: every `send` gives `Err(Closed)`, and every `recv`
    /// `None` once the queue is empty.
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.wake(false);
        self.wake(true);
    }

    /// The tasks parked to send, else to receive.
    fn side(&self, send: bool) -> &Waiters {
        if send { &self.to_send } else { &self.to_recv }
    }

    /// How many `send`s, else `recv`s, can complete now: one for each free
    /// place, or message. `usize::MAX` is any number, each with the same
    /// result; under [`Order::Oldest`] it then stays so, while `Drawn`
    /// says it whenever one can complete, as all may try.
    fn open(&self, send: bool) -> usize {
        let (some, any) = if send {
            (self.cap.saturating_sub(self.len), self.send_closed())
        } else {
            (self.len, self.len == 0 && (self.closed || self.no_sender()))
        };
        if any || (some > 0 && self.order == Order::Drawn) {
            usize::MAX
        } else {
            some
        }
    }

    /// Wakes the tasks waiting to send, else to receive, that can now.
    fn wake(&self, send: bool) {
        self.side(send).wake_first(self.open(send));
    }

    /// Whether a `recv` can complete now, were no other task to want it.
    pub(crate) fn recv_ready(&self) -> bool {
        self.open(false) > 0
    }

    /// Whether the `send`, else `recv`, of the running task completes now.
    /// One that is `back` from its park has what it was woken for; a new
    /// one goes behind the tasks that wait, and those woken that have not
    /// run, unless it takes nothing from them (BK-115).
    pub(crate) fn takes(&self, send: bool, back: bool) -> bool {
        match self.open(send) {
            0 => false,
            usize::MAX => true,
            _ => back || !self.side(send).any(),
        }
    }

    /// Whether task `n`, parked in one `send`, else `recv`, of this
    /// channel, can go on: the tasks ahead of it leave it something.
    pub(crate) fn turn_came(&self, send: bool, n: *mut Node) -> bool {
        // SAFETY: a parked task's live node, in this list.
        unsafe { Node::among(n, self.open(send)) }
    }

    /// Whether a `send` gives `Err(Closed)`.
    pub(crate) fn send_closed(&self) -> bool {
        self.closed || self.receivers == 0
    }

    /// Slot `i` of the ring, counted from the start of the buffer.
    fn at(&self, i: usize) -> *mut u8 {
        // SAFETY: `i % room < room`, inside the buffer.
        unsafe { self.buf.add((i % self.room) * self.size) }
    }

    /// Doubles the buffer, at most to `cap`, with the queued messages
    /// moved to its start in order. A size past memory is out of memory.
    fn grow(&mut self) {
        let _mine = races::mine();
        let room = (self.room.saturating_mul(2)).clamp(1, self.cap);
        let Some(bytes) = room.checked_mul(self.size.max(1)) else {
            sys::out_of_memory();
        };
        let buf = sys::alloc(bytes);
        for i in 0..self.len {
            // SAFETY: a queued message of `size` bytes to slot `i < room`
            // of the new block.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    self.at(self.head + i),
                    buf.add(i * self.size),
                    self.size,
                );
            }
        }
        self.free_buf();
        self.buf = buf;
        self.room = room;
        self.head = 0;
        // SAFETY: the slots past those just filled, inside the new block.
        let free = unsafe { buf.add(self.len * self.size) };
        fiber::hide(free, (room - self.len) * self.size);
    }

    /// Frees the ring buffer, whose messages were moved out.
    fn free_buf(&mut self) {
        fiber::show(self.buf, self.room * self.size);
        sys::free_raw(self.buf);
    }

    /// Queues the `size`-byte message at `m`; the channel owns it now.
    /// The caller has checked `len < cap`.
    pub(crate) fn push(&mut self, m: *const u8) {
        self.keys.give();
        let _mine = races::mine();
        if self.len == self.room {
            self.grow();
        }
        let to = self.at(self.head + self.len);
        fiber::show(to, self.size);
        // SAFETY: a free slot of `size` bytes; `m` holds a message.
        unsafe { core::ptr::copy_nonoverlapping(m, to, self.size) };
        self.len += 1;
        self.wake(false);
    }

    /// How many messages are queued.
    pub(crate) fn queued(&self) -> usize {
        self.len
    }

    /// Moves the oldest message to `out`; false when none is queued.
    pub(crate) fn pop(&mut self, out: *mut u8) -> bool {
        if self.len == 0 {
            return false;
        }
        self.keys.take();
        let _mine = races::mine();
        let from = self.at(self.head);
        // SAFETY: a queued message of `size` bytes; `out` holds as many.
        unsafe { core::ptr::copy_nonoverlapping(from, out, self.size) };
        fiber::hide(from, self.size);
        self.head = (self.head + 1) % self.room;
        self.len -= 1;
        self.wake(true);
        if self.recv_ready() && self.len == 0 {
            // The last message there will be: every other `recv` gives
            // `None`.
            self.wake(false);
        }
        true
    }

    /// Takes every queued message out, with the ring buffer they are in: the
    /// channel is empty.
    fn detach(&mut self) -> Left {
        let _mine = races::mine();
        let left = Left {
            buf: core::mem::replace(&mut self.buf, core::ptr::null_mut()),
            room: core::mem::take(&mut self.room),
            head: core::mem::take(&mut self.head),
            len: core::mem::take(&mut self.len),
            size: self.size,
            release: self.release,
            keys: core::mem::replace(&mut self.keys, races::Keys::new()),
        };
        if left.len > 0 {
            self.wake(true);
        }
        left
    }
}

/// The messages that a channel's going left, the caller's alone: to be
/// released without the scheduler's lock, as one may hold an end of any
/// channel.
#[must_use]
struct Left {
    buf: *mut u8,
    room: usize,
    head: usize,
    len: usize,
    size: usize,
    release: Drop,
    keys: races::Keys,
}

impl Left {
    /// Releases every message, oldest first, and frees the buffer. One may
    /// hold a `Sender` of the channel they were in, which goes after this
    /// returns: the release that called here drains what it finds later
    /// (BK-21).
    fn go(mut self) {
        self.release();
        if !self.buf.is_null() {
            fiber::show(self.buf, self.room * self.size);
            sys::free_raw(self.buf);
        }
    }

    fn release(&mut self) {
        if self.release.is_some() {
            sched::unlocked(b"a message was released under the scheduler's lock");
        }
        while self.len > 0 {
            // SAFETY: a slot of the buffer, which has a message, so room.
            let m = unsafe { self.buf.add(self.head * self.size) };
            self.head = (self.head + 1) % self.room;
            self.len -= 1;
            self.keys.take();
            if let Some(r) = self.release {
                r(m);
            }
            fiber::hide(m, self.size);
        }
    }
}

/// A channel's record that nothing names any longer, and what was queued.
#[must_use]
pub(crate) struct Gone(*mut Chan, Left);

impl Gone {
    /// Releases what was queued and frees the record.
    pub(crate) fn free(self) {
        self.1.go();
        count::free_obj(self.0.cast());
    }
}

/// The pending timers by instant, then in the order made. Each queues into
/// a channel of its own (TK-4), so which of two due together fires first
/// shows only in the order their receivers then run (BK-111).
impl Timed for Chan {
    type Key = (i64, u64);

    unsafe fn key(c: *mut Chan) -> (i64, u64) {
        // SAFETY: the caller's; a listed channel has a timer.
        unsafe { ((*c).timer.unwrap_or(i64::MAX), (*c).id) }
    }

    unsafe fn place(c: *mut Chan) -> *mut usize {
        // SAFETY: the caller's.
        unsafe { &raw mut (*c).timer_at }
    }
}

/// One more reference to channel `c`.
pub(crate) fn hold(c: *mut Chan) {
    // SAFETY: a live record.
    unsafe { (*c).refs += 1 };
}

/// Drops a reference to channel `c`; at the last, gives the record to free,
/// once the lock is let go.
#[must_use]
fn unhold(c: *mut Chan) -> Option<Gone> {
    // SAFETY: a live record, which its last reference frees.
    unsafe {
        (*c).refs = (*c).refs.saturating_sub(1);
        races::give(c.cast());
        if (*c).refs > 0 {
            return None;
        }
        races::take(c.cast());
        Some(Gone(c, (*c).detach()))
    }
}

/// [`unhold`] of a channel with a timer: its messages, instants, hold
/// nothing, so the record may go in the same hold of the lock.
pub(crate) fn unhold_timed(c: *mut Chan) {
    if let Some(gone) = unhold(c) {
        gone.free();
    }
}

/// A new end of channel `c`, one owner, marked: ends cross tasks. The
/// channel is as yet the caller's alone.
pub(crate) fn end(c: *mut Chan, sender: bool) -> *mut End {
    let e: *mut End = count::new_marked(core::mem::size_of::<End>()).cast();
    hold(c);
    // SAFETY: a fresh block the size of an `End`; `c` is live.
    unsafe {
        e.write(End {
            count: 1 | count::SHARED,
            chan: c,
            sender,
        });
        if sender {
            (*c).senders += 1;
        } else {
            (*c).receivers += 1;
        }
    }
    e
}

/// The channel end `e` names.
pub(crate) fn chan_of(e: *const End) -> *mut Chan {
    // SAFETY: an end lives while a handle names it.
    unsafe { (*e).chan }
}

/// The last owner of end `e` went: one `Sender` (or `Receiver`) fewer
/// on its channel. What is queued goes with the last `Receiver`, as no one
/// can take it, and nothing is queued after: a message may hold a `Sender`
/// of this channel, and neither may keep the other (DOC-SPEC 10, "No
/// cycles"; MS-12). The count module frees `e` after.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_end_drop(e: *mut u8) {
    let e: *mut End = e.cast();
    let c = chan_of(e);
    let mut left = None;
    let held = sched::lock();
    // SAFETY: the end's channel is live while the end is.
    unsafe {
        if (*e).sender {
            (*c).senders = (*c).senders.saturating_sub(1);
            if (*c).no_sender() {
                (*c).wake(false);
            }
        } else {
            (*c).receivers = (*c).receivers.saturating_sub(1);
            if (*c).no_receiver() {
                (*c).wake(true);
                stop_timer(c);
                left = Some((*c).detach());
            }
        }
    }
    let gone = unhold(c);
    drop(held);
    if let Some(left) = left {
        left.go();
    }
    if let Some(gone) = gone {
        gone.free();
    }
}

/// Gives live channel `c` a timer that fires at `at`, pending in `timers`,
/// which stays at its address and holds the record until the timer fires
/// or stops.
pub(crate) fn start_timer(c: *mut Chan, timers: *mut Heap<Chan>, at: i64) {
    hold(c);
    // SAFETY: the caller's; the record is now held.
    unsafe {
        (*c).timer = Some(at);
        (*c).timers = timers;
        (*timers).insert(c);
    }
}

/// Channel `c`'s pending timer, if it has one, never fires: its last
/// `Receiver` went (TK-18), or the program ends.
fn stop_timer(c: *mut Chan) {
    // SAFETY: a live record, and the heap its timer is in; the reference
    // dropped is the heap's.
    unsafe {
        let stopped = {
            let _mine = races::mine();
            (*c).timer.take().is_some() && (*(*c).timers).remove(c)
        };
        if stopped {
            unhold_timed(c);
        }
    }
}

/// Takes each timer due at `now` out of `timers`, its `Instant` queued in
/// its channel (`World::fire_timers`; TK-4).
pub(crate) fn fire_due(timers: &mut Heap<Chan>, now: i64) {
    while let Some((c, (at, _))) = timers.first()
        && at <= now
    {
        timers.remove(c);
        // SAFETY: the heap's reference, dropped last, holds the record.
        unsafe {
            (*c).timer = None;
            // The push wakes the receivers, for the timer's going too.
            (*c).push((&raw const at).cast());
        }
        unhold_timed(c);
    }
}

/// Stops every timer in `timers` and frees the heap.
pub(crate) fn stop_timers(timers: &mut Heap<Chan>) {
    while let Some((c, _)) = timers.first() {
        stop_timer(c);
    }
    timers.free();
}

/// The list of the tasks parked to send on channel `c`, else to receive.
pub(crate) fn waiters(c: *mut Chan, send: bool) -> *mut Waiters {
    // SAFETY: a live record; the list stays at its address in it.
    unsafe {
        if send {
            &raw mut (*c).to_send
        } else {
            &raw mut (*c).to_recv
        }
    }
}

/// The list arm `a` of a `select` waits in.
pub(crate) fn arm_waiters(a: *const Arm) -> *mut Waiters {
    // SAFETY: an arm of a waiting select, whose frame holds its end.
    unsafe { waiters(chan_of((*a).end), (*a).send != 0) }
}

/// The scope arm `a` waits through.
pub(crate) fn arm_scope(a: &Arm) -> *mut u8 {
    a.scope
}

/// Whether arm `i`, `a`, of the `select` task `n` waits in can be made
/// ([`Chan::turn_came`]).
pub(crate) fn arm_came(a: &Arm, i: usize, n: *mut Node) -> bool {
    // SAFETY: a waiting select's ends are held by its frame, and its node
    // is in a list for each arm.
    unsafe { Node::among_each(n, i, (*chan_of(a.end)).open(a.send != 0)) }
}

/// Keeps for task `n`, woken in `wait`, each operation it can make now.
/// Of a `select`'s it makes one: [`left`] passes the others on.
pub(crate) fn grant(wait: Wait, n: *mut Node) {
    let one = |c: *mut Chan, send: bool| {
        // SAFETY: a parked task's channel is held by its call.
        unsafe { Node::grant_one(n, (*c).turn_came(send, n)) };
    };
    match wait {
        Wait::Recv(c) => one(c, false),
        Wait::Send(c) => one(c, true),
        Wait::Select(a, k) => {
            for (i, a) in arms(a, k).iter().enumerate() {
                // SAFETY: as in `arm_came`.
                unsafe { Node::grant(n, i, arm_came(a, i, n)) };
            }
        }
        Wait::None | Wait::Net(..) | Wait::Host(_) | Wait::Cell(_) | Wait::Par(_) => {}
    }
}

/// Whether the running task's `select` can make arm `i`, `a`: a new one as
/// [`Chan::takes`] says, and one back from its park, whose node is `back`,
/// what [`grant`] kept for it. Under [`Order::Drawn`] nothing is kept.
pub(crate) fn arm_takes(a: &Arm, i: usize, back: Option<*mut Node>) -> bool {
    // SAFETY: the running select's ends are held by its frame, and its
    // task's last wait was on the same arms.
    unsafe {
        let ch = &*chan_of(a.end);
        match back {
            Some(n) if ch.order == Order::Oldest => Node::granted(n, i),
            _ => ch.takes(a.send != 0, false),
        }
    }
}

/// Whether `wait` is on one channel that has nothing for it, whoever else
/// waits there.
pub(crate) fn has_nothing(wait: Wait) -> bool {
    match wait {
        // SAFETY: the waiting call holds the channel.
        Wait::Recv(c) => unsafe { (*c).open(false) == 0 },
        // SAFETY: as above.
        Wait::Send(c) => unsafe { (*c).open(true) == 0 },
        _ => false,
    }
}

/// The running task is back from `wait`, and in no list: wakes the tasks
/// that waited behind it, which may have more left to them than it takes,
/// when it is cancelled or its `select` makes another arm. The next
/// decision judges them, after the task took what it does.
pub(crate) fn left(wait: Wait) {
    let pass = |c: *mut Chan, send: bool| {
        // SAFETY: the running task's ends hold what it waited for.
        let ch = unsafe { &*c };
        // What let any number go on woke them all.
        if ch.open(send) != usize::MAX {
            ch.wake(send);
        }
    };
    match wait {
        Wait::Recv(c) => pass(c, false),
        Wait::Send(c) => pass(c, true),
        Wait::Select(a, n) => {
            for arm in arms(a, n) {
                pass(chan_of(arm.end), arm.send != 0);
            }
        }
        Wait::None | Wait::Net(..) | Wait::Host(_) | Wait::Cell(_) | Wait::Par(_) => {}
    }
}

/// The arms `arms..arms + n` as a slice.
pub(crate) fn arms<'a>(arms: *const Arm, n: usize) -> &'a [Arm] {
    if arms.is_null() || n == 0 {
        return &[];
    }
    // SAFETY: the compiled select's array of `n` arms, live while it waits.
    unsafe { core::slice::from_raw_parts(arms, n) }
}

/// Writes what a task blocked in `wait` waits for, as a deadlock report
/// line ends (`agl-interp` `deadlock_report`).
pub(crate) fn write_wait(wait: Wait, put: &mut impl FnMut(&[u8])) {
    let id = |c: *mut Chan, put: &mut dyn FnMut(&[u8])| {
        // SAFETY: a waiter's channel is live.
        crate::sched::number(unsafe { (*c).id }, put);
    };
    match wait {
        Wait::None => {}
        Wait::Recv(c) => {
            put(b"to receive on channel ");
            id(c, put);
        }
        Wait::Send(c) => {
            put(b"to send on channel ");
            id(c, put);
        }
        Wait::Select(a, n) => {
            put(b"to select: ");
            for (i, arm) in arms(a, n).iter().enumerate() {
                if i > 0 {
                    put(b", ");
                }
                put(if arm.send != 0 {
                    b"send on channel " as &[u8]
                } else {
                    b"receive on channel "
                });
                id(chan_of(arm.end), put);
            }
        }
        Wait::Net(crate::sim::net::NetWait::Accept, _) => put(b"to accept a connection"),
        Wait::Net(crate::sim::net::NetWait::Read, _) => put(b"to read from a connection"),
        Wait::Net(crate::sim::net::NetWait::Http, _) => put(b"for an HTTP response"),
        Wait::Host(_) => put(b"for host I/O"),
        // Nor this, whose value a running task has.
        Wait::Cell(_) => put(b"for a `Locked`"),
        // Never reported: with a `par_map` open there is no deadlock.
        Wait::Par(_) => put(b"for a `par_map`"),
    }
}

/// A `Locked` cell (`agl-interp` `CellRec`): a counted object marked at
/// creation, its value after this head. While `Locked.with` runs the
/// value is out and the slot empty.
///
/// Its word is one task's from [`enter`] to [`leave`]: only it touches the
/// value. A task that finds it taken waits in the cell's list, under the
/// scheduler's lock, and the one that leaves hands the word to whoever has
/// waited longest.
///
/// So no one ever borrows the whole of it: while one task has the lock,
/// another may take the word, change the value or add an owner.
#[repr(C)]
pub struct Cell {
    count: i64,
    size: usize,
    release: Drop,
    full: bool,
    word: Word,
    /// The parked task that the word was handed to and that has not run yet.
    /// The lock guards this and the list.
    owner: *mut Node,
    waiters: Waiters,
}

// reason: the unit tests build without the callers of some.
#[cfg_attr(test, allow(dead_code))]
impl Cell {
    /// The list of the tasks that wait for `c`'s value.
    pub(crate) fn waiters(c: *mut Cell) -> *mut Waiters {
        // SAFETY: a live cell.
        unsafe { &raw mut (*c).waiters }
    }

    /// Whether `c`'s word was handed to the task of `n`, which waits for it.
    pub(crate) fn handed_to(c: *mut Cell, n: *mut Node) -> bool {
        // SAFETY: a live cell, whose owner the lock guards.
        unsafe { (*c).owner == n }
    }

    /// The task of `n` is back from its wait, and in no list: whether it has
    /// `c`'s word, or none if it is to wait on. One that is `cancelled` has
    /// not, and hands on what it was woken for.
    fn arrived(c: *mut Cell, n: *mut Node, cancelled: bool) -> Option<bool> {
        let has = Cell::handed_to(c, n);
        if has {
            // SAFETY: as in `handed_to`.
            unsafe { (*c).owner = core::ptr::null_mut() };
            if cancelled {
                Cell::hand_on(c);
            }
        }
        (has || cancelled).then_some(!cancelled)
    }

    /// Under the lock, the running task's word of `c` goes to the task that has
    /// waited longest, or is free if none waits.
    fn hand_on(c: *mut Cell) {
        // SAFETY: a live cell, whose owner and list the lock guards.
        unsafe {
            match (*c).waiters.oldest() {
                Some(n) => {
                    (*c).owner = n;
                    (*c).waiters.wake_first(1);
                }
                None => (*c).word.free(),
            }
        }
    }
}

/// Lets go of cell `c`'s word. The lock is taken only where a task waits.
fn leave(c: *mut Cell) {
    // SAFETY: a live cell, whose word the running task has.
    unsafe {
        if !(*c).word.give() {
            let _held = sched::lock();
            Cell::hand_on(c);
        }
    }
}

fn value_of(c: *mut Cell) -> *mut u8 {
    // SAFETY: the value follows the head in the same block.
    unsafe { c.cast::<u8>().add(core::mem::size_of::<Cell>()) }
}

/// What hands cell `c`'s value from one task to the next. Not its count
/// word, to which the drop of any handle hands over too.
fn hand_over(c: *mut Cell) -> *const u8 {
    // SAFETY: a live cell.
    unsafe { (&raw const (*c).size).cast() }
}

/// Stores the `size`-byte value at `v` into cell `c`'s empty slot, and
/// marks it: it can be read by any task (GT-17, GT-19).
fn put_value(c: *mut Cell, v: *const u8) {
    // SAFETY: a live cell whose slot holds `size` bytes.
    unsafe {
        core::ptr::copy_nonoverlapping(v, value_of(c), (*c).size);
        (*c).full = true;
        count::agl_rt_mark_into(value_of(c), (*c).release);
        races::give(hand_over(c));
    }
}

/// `task.locked(io, value)`: a cell that owns the `size`-byte value at
/// `v`, whose `Release` helper is `release`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_locked(v: *const u8, size: i64, release: Drop) -> *mut Cell {
    let size = usize::try_from(size).unwrap_or(0);
    let c: *mut Cell = count::new_marked(core::mem::size_of::<Cell>() + size).cast();
    // SAFETY: a fresh block of a head and `size` bytes.
    unsafe {
        c.write(Cell {
            count: 1 | count::SHARED,
            size,
            release,
            full: false,
            word: Word::new(),
            owner: core::ptr::null_mut(),
            waiters: Waiters::new(),
        });
    }
    put_value(c, v);
    c
}

/// Copies cell `c`'s value to `out`. The running task has the word.
fn copy_out(c: *mut Cell, out: *mut u8) {
    races::take(hand_over(c));
    // SAFETY: a full slot of `size` bytes; `out` holds as many.
    unsafe { core::ptr::copy_nonoverlapping(value_of(c), out, (*c).size) };
    races::give(hand_over(c));
}

/// `Locked.read`: 0 when the value was copied to `out`, an owner more added by
/// `retain`; 1 (`Err(Cancelled)`) unless the running task `has` the word, for
/// it was cancelled before it got that (TK-5). The owner is there before the
/// word goes: the next to have it may release the cell's own.
fn read(c: *mut Cell, has: bool, out: *mut u8, retain: Retain) -> i32 {
    if !has {
        return CANCELLED;
    }
    copy_out(c, out);
    if let Some(retain) = retain {
        retain(out);
    }
    leave(c);
    OK
}

/// `Locked.with` takes the value out to `out`, as [`read`] does, leaving the
/// slot empty and the word taken: no task has the value until
/// [`agl_rt_with_put`] fills it.
pub(crate) fn take(c: *mut Cell, has: bool, out: *mut u8) -> i32 {
    if !has {
        return CANCELLED;
    }
    copy_out(c, out);
    sched::hold();
    // SAFETY: a live cell.
    unsafe { (*c).full = false };
    OK
}

/// `Locked.with`'s body returned or trapped: its value goes back into the
/// cell (DOC-SPEC 11, "A trap inside `with`").
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_with_put(c: *mut Cell, v: *const u8) {
    put_value(c, v);
    sched::let_go();
    leave(c);
}

/// The last owner of cell `c` went: its value, unless the slot is empty,
/// is released. The count module frees `c` after.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_cell_drop(c: *mut u8) {
    let c: *mut Cell = c.cast();
    sched::unlocked(b"a cell's value was released under the scheduler's lock");
    // SAFETY: a cell whose last owner went.
    unsafe {
        if (*c).full
            && let Some(r) = (*c).release
        {
            (*c).full = false;
            r(value_of(c));
        }
    }
}

#[cfg(not(test))]
mod run {
    use super::{Arm, CANCELLED, CLOSED, Cell, Chan, End, NONE, OK, Wait, chan_of, end};
    use crate::count::Drop;
    use crate::list::Retain;
    use crate::sched::run::{Scope, block, blocked, lock, new_chan_id, soft_yield};
    use crate::sched::run::{add_timer, now, running_node};

    /// `task.channel(io, capacity: cap)` of `size`-byte messages that
    /// `release` releases: writes the `Sender` and the `Receiver` to
    /// `out`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_channel(cap: i64, size: i64, release: Drop, out: *mut *mut End) {
        let cap = usize::try_from(cap).unwrap_or(1);
        let size = usize::try_from(size).unwrap_or(0);
        let c = Chan::make(new_chan_id(), cap, size, release);
        // SAFETY: `out` holds two pointers.
        unsafe {
            out.write(end(c, true));
            out.add(1).write(end(c, false));
        }
    }

    /// `io.clock.after(span)`: a `Receiver` of a capacity-1 channel whose
    /// pending timer queues the `Instant` it fires at (TK-11). Null when
    /// that instant is past `Instant`'s range, which the caller traps.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_after(span: i64) -> *mut End {
        let Some(at) = crate::cap::wake_time(now(), span) else {
            return core::ptr::null_mut();
        };
        let c = Chan::make(new_chan_id(), 1, 8, None);
        let rx = end(c, false);
        add_timer(c, at);
        rx
    }

    /// `Sender.close`: not a switch point.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_close(e: *mut End) {
        let _held = lock();
        // SAFETY: a live end's channel.
        unsafe { (*chan_of(e)).close() };
    }

    /// `Sender.send` through `scope` of the message at `m`, at `site`
    /// (`agl-interp` `send`): a switch point ([`soft_yield`]), then `OK`
    /// once queued (the channel owns the message), `CANCELLED` or `CLOSED`
    /// (the caller still does).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_send(e: *mut End, scope: *mut Scope, m: *const u8, site: i32) -> i32 {
        let c = chan_of(e);
        let mut w = soft_yield();
        let mut back = false;
        loop {
            if blocked(scope) {
                return CANCELLED;
            }
            // SAFETY: the caller's end holds the record.
            let ch = unsafe { &mut *c };
            if ch.send_closed() {
                return CLOSED;
            }
            if ch.takes(true, back) {
                ch.push(m);
                return OK;
            }
            w = block(w, Wait::Send(c), scope, site);
            back = true;
        }
    }

    /// `Receiver.recv` through `scope` into `out`, at `site`: a switch
    /// point ([`soft_yield`]), then `OK` with a message, `NONE` once closed
    /// or with no sender left and drained, or `CANCELLED`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_recv(e: *mut End, scope: *mut Scope, out: *mut u8, site: i32) -> i32 {
        let c = chan_of(e);
        let mut w = soft_yield();
        let mut back = false;
        loop {
            if blocked(scope) {
                return CANCELLED;
            }
            // SAFETY: as in `agl_rt_send`.
            let ch = unsafe { &mut *c };
            if ch.takes(false, back) {
                return if ch.pop(out) { OK } else { NONE };
            }
            w = block(w, Wait::Recv(c), scope, site);
            back = true;
        }
    }

    /// `select` over `n` live arms at `site` (`agl-interp` `select.rs`):
    /// a decision; -1 when no arm is live (`else`); -2 when a live arm's
    /// scope is cancelled (rule 8); else the index of the arm made, its
    /// `status` set: the arms it can make ([`super::arm_takes`]) in written
    /// order and one draw when two or more are (TK-16).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_select(arms: *mut Arm, n: i64, site: i32) -> i64 {
        let n = usize::try_from(n).unwrap_or(0);
        let mut w = soft_yield();
        if n == 0 {
            return -1;
        }
        let mut back = None;
        loop {
            let live = super::arms(arms, n);
            if live.iter().any(|a| blocked(a.scope.cast())) {
                return -2;
            }
            let ready = |(i, a): &(usize, &Arm)| super::arm_takes(a, *i, back);
            let k = live.iter().enumerate().filter(ready).count();
            if k > 0 {
                let at = w.draw(k);
                let pick = live.iter().enumerate().filter(ready).nth(at);
                let Some((i, _)) = pick else {
                    crate::sched::run::internal(b"a `select` drew past its arms");
                };
                // SAFETY: arm `i` of the caller's array.
                let a = unsafe { &mut *arms.add(i) };
                if k > 1 && crate::simulated() {
                    let at = crate::sched::run::since_epoch(now());
                    crate::trace::select(at, k, usize::try_from(a.index).unwrap_or(0));
                }
                // SAFETY: the arm's end holds the record.
                let ch = unsafe { &mut *chan_of(a.end) };
                a.status = if a.send == 0 {
                    if ch.pop(a.slot) { OK } else { NONE }
                } else if ch.send_closed() {
                    CLOSED
                } else {
                    ch.push(a.slot);
                    OK
                };
                return i as i64;
            }
            w = block(w, Wait::Select(arms, n), core::ptr::null_mut(), site);
            back = Some(running_node());
        }
    }

    /// Takes cell `c`'s word for the running task, which waits through `scope`
    /// while another has it; false once that is cancelled.
    fn enter(c: *mut Cell, scope: *mut Scope) -> bool {
        // SAFETY: a live cell.
        !blocked(scope) && (unsafe { (*c).word.take() } || wait_for(c, scope))
    }

    #[cold]
    #[inline(never)]
    fn wait_for(c: *mut Cell, scope: *mut Scope) -> bool {
        let mut w = lock();
        // SAFETY: a live cell, whose list the lock guards.
        unsafe {
            if (*c).word.want() {
                return true;
            }
            loop {
                // Never reported, so at no site: its owner runs.
                w = block(w, Wait::Cell(c), scope, 0);
                if let Some(has) = Cell::arrived(c, running_node(), blocked(scope)) {
                    return has;
                }
            }
        }
    }

    /// `Locked.read` through `scope`: 0 with the value copied to `out`, which
    /// `retain` makes an owner, 1 `Err(Cancelled)`. A switch point only where
    /// another worker's task has the value.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_read(
        c: *mut Cell,
        scope: *mut Scope,
        out: *mut u8,
        retain: Retain,
    ) -> i32 {
        super::read(c, enter(c, scope), out, retain)
    }

    /// `Locked.with` through `scope` takes the value out to `out`, as
    /// [`agl_rt_read`] reads it.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_with_take(c: *mut Cell, scope: *mut Scope, out: *mut u8) -> i32 {
        super::take(c, enter(c, scope), out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn release_none(_: *mut u8) {}

    /// A channel with a timer at `at` in `timers`, and its `Receiver`.
    fn timer(timers: &mut Heap<Chan>, id: u64, at: i64) -> (*mut Chan, *mut End) {
        let c = Chan::make(id, 1, 8, None);
        let rx = end(c, false);
        start_timer(c, timers, at);
        (c, rx)
    }

    #[test]
    fn a_timer_whose_last_receiver_goes_leaves_at_once_unfired() {
        let _g = crate::count::serial();
        let mut timers = Heap::new();
        let live = crate::count::stats()[0];
        let made: Vec<_> = (0..4).map(|i| timer(&mut timers, i, 10)).collect();
        let (c, rx) = made[1];
        let copy = end(c, false);
        agl_rt_end_drop(rx.cast());
        fire_due(&mut timers, 9);
        // SAFETY: an end is left.
        unsafe {
            assert_eq!((*c).timer, Some(10), "a `Receiver` is left; not due");
            // Held here, to look at it after.
            hold(c);
            agl_rt_end_drop(copy.cast());
            assert_eq!(((*c).timer, (*c).refs), (None, 1));
        }
        // The first, whose record goes with its timer.
        agl_rt_end_drop(made[0].1.cast());
        assert_eq!(timers.first().map(|f| f.1), Some((10, 2)));
        fire_due(&mut timers, 10);
        assert!(timers.first().is_none());
        // SAFETY: still held.
        assert_eq!(unsafe { (*c).len }, 0, "nothing queued");
        unhold_timed(c);
        for i in [2, 3] {
            // SAFETY: its `Receiver` holds it; an `Instant` was queued.
            assert_eq!(unsafe { ((*made[i].0).len, (*made[i].0).refs) }, (1, 1));
            agl_rt_end_drop(made[i].1.cast());
        }
        // The ends' own blocks, which the count module frees after.
        assert_eq!(crate::count::stats()[0] - live, 5, "every record went");
    }

    #[test]
    fn stopping_every_timer_leaves_each_receiver_an_end_and_drops_once() {
        let _g = crate::count::serial();
        let mut timers = Heap::new();
        let made = [5, 3, 4].map(|at| timer(&mut timers, 0, at));
        stop_timers(&mut timers);
        for (c, rx) in made {
            // SAFETY: its `Receiver` holds it.
            unsafe {
                assert_eq!(((*c).refs, (*c).timer), (1, None));
                assert!((*c).recv_ready(), "`None`");
            }
            agl_rt_end_drop(rx.cast());
        }
    }

    #[test]
    fn timers_fire_by_instant_then_id_the_last_instant_included() {
        let _g = crate::count::serial();
        let mut timers = Heap::new();
        for (id, at) in [(1, i64::MAX), (2, 7), (3, 5), (4, 5)] {
            timer(&mut timers, id, at);
        }
        let mut seen = Vec::new();
        while let Some((_, (at, id))) = timers.first() {
            seen.push((at, id));
            // One at a time: those due together leave together.
            if seen.len() == 1 {
                fire_due(&mut timers, 5);
                assert_eq!(timers.first().map(|f| f.1), Some((7, 2)));
            } else {
                fire_due(&mut timers, at);
            }
        }
        assert_eq!(seen, [(5, 3), (7, 2), (i64::MAX, 1)]);
    }

    #[test]
    fn a_due_timer_queues_its_instant_and_counts_as_a_sender_until_then() {
        let _g = crate::count::serial();
        let mut timers = Heap::new();
        let (c, _rx) = timer(&mut timers, 0, 10);
        // SAFETY: its `Receiver` holds it.
        let ch = unsafe { &mut *c };
        assert!(!ch.recv_ready(), "a pending timer is a live sender");
        fire_due(&mut timers, 10);
        let mut at = 0i64;
        assert!(ch.pop((&raw mut at).cast()));
        assert_eq!(at, 10);
        assert!(ch.recv_ready(), "fired, no sender: `None` next");
    }

    /// The sum of the messages [`sum_release`] released.
    static SUMMED: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

    extern "C" fn sum_release(m: *mut u8) {
        // SAFETY: an `Int` message.
        let v = unsafe { *m.cast::<i64>() };
        SUMMED.fetch_add(v, core::sync::atomic::Ordering::Relaxed);
    }

    /// The messages [`count_release`] released.
    static COUNTED: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

    extern "C" fn count_release(_: *mut u8) {
        COUNTED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn what_is_detached_releases_each_message_of_a_wrapped_ring_once() {
        let _serial = crate::count::serial();
        let c = Chan::make(0, 16, 8, Some(count_release));
        // SAFETY: a fresh record, kept until the `unhold` below.
        let ch = unsafe { &mut *c };
        let mut out = 0i64;
        // A full ring, two taken (released by nobody: popped), two more
        // queued past the end of the buffer.
        for m in 0..FIRST_ROOM + 2 {
            if m == FIRST_ROOM {
                for _ in 0..2 {
                    assert!(ch.pop((&raw mut out).cast()));
                }
            }
            let v = i64::try_from(m).unwrap_or(0);
            ch.push((&raw const v).cast());
        }
        assert_eq!(ch.room, FIRST_ROOM, "not grown");
        assert!(ch.head + ch.len > ch.room, "wrapped");
        let left = ch.detach();
        assert_eq!(ch.len, 0, "none left");
        assert_eq!(COUNTED.load(core::sync::atomic::Ordering::Relaxed), 0);
        left.go();
        assert_eq!(COUNTED.load(core::sync::atomic::Ordering::Relaxed), 4);
        let v = 9i64;
        ch.push((&raw const v).cast());
        assert!(ch.pop((&raw mut out).cast()));
        assert_eq!(out, 9, "the ring still works");
        unhold(c).expect("its one reference").free();
    }

    /// A message that may drop a `Sender` is never released in a hold of the
    /// lock, which that would take again.
    #[test]
    #[should_panic(expected = "a message was released under the scheduler's lock")]
    fn a_message_released_under_the_lock_is_caught() {
        let _serial = crate::count::serial();
        let c = Chan::make(0, 1, 8, Some(release_none));
        // SAFETY: a fresh record, never freed.
        let ch = unsafe { &mut *c };
        ch.push((&raw const c).cast());
        let _held = sched::lock();
        ch.detach().go();
    }

    /// Nor is any counted object, whether or not this is its last owner: the
    /// drop function of the last may do the same.
    #[test]
    #[should_panic(expected = "an owner was dropped under the scheduler's lock")]
    fn an_owner_dropped_under_the_lock_is_caught() {
        let mut two_owners = 2i64;
        let _held = sched::lock();
        count::release((&raw mut two_owners).cast(), None);
    }

    /// Without the check this test would wait for itself.
    #[test]
    #[should_panic(expected = "the scheduler's lock was taken twice")]
    fn a_lock_taken_twice_is_caught() {
        let _held = sched::lock();
        let _again = sched::lock();
    }

    /// Queues `queued` more messages of the channel, then takes `taken`,
    /// checking each: message `n` is `size` bytes of `n`.
    fn pass(ch: &mut Chan, next: &mut (u8, u8), queued: u8, taken: u8) {
        for _ in 0..queued {
            ch.push(vec![next.0; ch.size].as_ptr());
            next.0 += 1;
        }
        for _ in 0..taken {
            let mut out = vec![0; ch.size];
            assert!(ch.pop(out.as_mut_ptr()));
            assert_eq!(out, vec![next.1; ch.size]);
            next.1 += 1;
        }
        check_slots(ch);
    }

    /// In a sanitizer build, each slot of the ring may be read just when
    /// it holds a message. One under 8 bytes shares an aligned 8 with
    /// others, so without a message it may stay readable.
    fn check_slots(ch: &Chan) {
        #[cfg(not(agl_sanitize))]
        let _ = ch;
        #[cfg(agl_sanitize)]
        for i in 0..ch.room {
            let readable = fiber::first_hidden(ch.at(ch.head + i), ch.size).is_null();
            if i < ch.len || ch.size >= 8 {
                assert_eq!(readable, i < ch.len, "slot {i} of {} bytes", ch.size);
            }
        }
    }

    #[test]
    fn messages_of_any_size_pass_through_a_ring_that_wraps_and_grows() {
        let _serial = crate::count::serial();
        for size in [0, 1, 4, 8, 12, 24] {
            // A capacity of 0 has room for one.
            for cap in [0, 1, 3, 10] {
                let c = Chan::make(0, cap, size, None);
                // SAFETY: a fresh record, kept until the `unhold` below.
                let ch = unsafe { &mut *c };
                check_slots(ch);
                let mut next = (1, 1);
                for _ in 0..3 {
                    pass(ch, &mut next, 1, 1);
                }
                if cap >= 3 {
                    // Wrapped, and for 10 grown while wrapped, to 8 and 10.
                    pass(ch, &mut next, 3, 2);
                    pass(ch, &mut next, 2, 1);
                }
                if cap == 10 {
                    pass(ch, &mut next, 4, 1);
                    pass(ch, &mut next, 5, 2);
                    assert_eq!(ch.room, 10);
                }
                ch.detach().go();
                check_slots(ch);
                next.1 = next.0;
                pass(ch, &mut next, 1, 0);
                unhold(c).expect("its one reference").free();
            }
        }
    }

    /// The faults the script needs the unit tests to report.
    #[cfg(agl_sanitize_bug)]
    mod bug {
        use super::*;

        /// Reads the first slot of a ring after `empty` took its message,
        /// given a place for it.
        fn read_after(empty: impl FnOnce(&mut Chan, *mut u8)) {
            let _serial = crate::count::serial();
            let c = Chan::make(0, 1, 8, None);
            // SAFETY: a fresh record, never freed.
            let ch = unsafe { &mut *c };
            let mut m = 1i64;
            ch.push((&raw const m).cast());
            let slot = ch.at(0);
            empty(ch, (&raw mut m).cast());
            // SAFETY: none: the slot is empty, though its block is live.
            unsafe { slot.read_volatile() };
        }

        #[test]
        fn seeded_load_of_a_taken_message() {
            read_after(|ch, out| assert!(ch.pop(out)));
        }

        #[test]
        fn seeded_load_of_a_dropped_message() {
            // The buffer is freed after, by `Left::go`.
            read_after(|ch, _| ch.detach().release());
        }
    }

    #[test]
    fn end_counts_follow_the_ends_and_free_the_record_at_the_last() {
        let _serial = crate::count::serial();
        SUMMED.store(0, core::sync::atomic::Ordering::Relaxed);
        let c = Chan::make(3, 5, 8, Some(sum_release));
        let (tx, rx) = (end(c, true), end(c, false));
        // SAFETY: the ends keep the record.
        let ch = unsafe { &mut *c };
        assert_eq!((ch.senders, ch.receivers, ch.refs), (1, 1, 2));
        assert_eq!(ch.room, FIRST_ROOM, "room grows on demand");
        let mut out = 0i64;
        // 1 2 3 4 queued, 1 2 taken, 5 6 7 queued: the ring wrapped, then
        // grew while wrapped.
        for m in 1..=7i64 {
            assert!((ch.open(true) > 0));
            ch.push((&raw const m).cast());
            if m <= 2 {
                assert!(ch.pop((&raw mut out).cast()));
                assert_eq!(out, m);
            }
        }
        assert_eq!((ch.len, ch.room), (5, 5), "doubled, at most `cap`");
        assert!(!(ch.open(true) > 0), "full at `cap`");
        assert!(ch.pop((&raw mut out).cast()));
        assert_eq!(out, 3, "in order across the growth");
        let m = 8i64;
        ch.push((&raw const m).cast());
        assert!(ch.pop((&raw mut out).cast()));
        assert_eq!(out, 4);
        assert!(ch.head + ch.len > ch.room, "wrapped as the record goes");
        agl_rt_end_drop(tx.cast());
        assert_eq!(ch.senders, 0);
        assert!(ch.recv_ready(), "messages, then `None`");
        assert!(!ch.send_closed(), "a `Receiver` is left");
        assert_eq!(ch.refs, 1);
        agl_rt_end_drop(rx.cast());
        assert_eq!(
            SUMMED.load(core::sync::atomic::Ordering::Relaxed),
            5 + 6 + 7 + 8,
            "each message left released once, at the last end"
        );
    }

    /// Releases a message that is a `Sender`.
    extern "C" fn sender_release(m: *mut u8) {
        // SAFETY: a queued `Sender`.
        count::release(unsafe { *m.cast::<*mut u8>() }, Some(agl_rt_end_drop));
    }

    #[test]
    fn a_queue_of_its_own_senders_goes_with_the_last_receiver() {
        let _serial = crate::count::serial();
        let live = || count::stats()[0];
        let before = live();
        let c = Chan::make(0, 4, 8, Some(sender_release));
        let (tx, rx) = (end(c, true), end(c, false));
        count::retain(tx.cast());
        for _ in 0..2 {
            // SAFETY: the ends keep the record.
            unsafe { (*c).push((&raw const tx).cast()) };
        }
        count::retain(tx.cast());
        count::release(rx.cast(), Some(agl_rt_end_drop));
        // SAFETY: `tx` keeps the record.
        let ch = unsafe { &*c };
        assert_eq!((ch.len, ch.senders, ch.refs), (0, 1, 1), "`tx` is left");
        assert!(ch.send_closed());
        count::release(tx.cast(), Some(agl_rt_end_drop));
        assert_eq!(live(), before, "the last `Sender` frees the record");
    }

    #[test]
    fn a_huge_capacity_takes_memory_only_as_messages_queue() {
        let _g = crate::count::serial();
        let c = Chan::make(0, usize::MAX, 8, None);
        let _rx = end(c, false);
        // SAFETY: the end keeps the record.
        let ch = unsafe { &mut *c };
        for m in 0..9i64 {
            ch.push((&raw const m).cast());
        }
        assert_eq!((ch.len, ch.room), (9, 16));
        let mut out = 0i64;
        assert!(ch.pop((&raw mut out).cast()));
        assert_eq!(out, 0);
    }

    #[test]
    fn a_full_channel_waits_and_a_receiverless_one_is_closed() {
        let _g = crate::count::serial();
        let c = Chan::make(0, 1, 8, None);
        let (tx, rx) = (end(c, true), end(c, false));
        // SAFETY: the ends keep the record.
        let ch = unsafe { &mut *c };
        let m = 1i64;
        ch.push((&raw const m).cast());
        assert!(!(ch.open(true) > 0), "full");
        agl_rt_end_drop(rx.cast());
        assert!(
            (ch.open(true) > 0) && ch.send_closed(),
            "no `Receiver`: `Err(Closed)`"
        );
        let _ = tx;
    }

    #[test]
    fn each_change_that_can_end_a_wait_queues_the_tasks_parked_for_it() {
        use crate::wake::{Board, Node, Order};
        let _g = crate::count::serial();
        let mut b = Box::new(Board::new(Order::Oldest));
        // Task 0 waits to receive and task 1 to send.
        let c = Chan::make(0, 2, 8, None);
        for (id, send) in [(0, false), (1, true)] {
            let n = Box::into_raw(Box::new(Node::new(id)));
            b.add(n);
            // SAFETY: a fresh node, and a record kept to the end.
            unsafe { Node::wait_on(n, waiters(c, send)) };
        }
        let mut woken = || {
            let mut ids: Vec<u64> = std::iter::from_fn(|| b.candidate())
                // SAFETY: the test never frees a node.
                .map(|n| unsafe { (*n).id })
                .collect();
            ids.sort_unstable();
            ids
        };
        hold(c);
        let ends = [end(c, true), end(c, true), end(c, false), end(c, false)];
        let drop_end = |i: usize| agl_rt_end_drop(ends[i].cast());
        // SAFETY: the record is held to the end.
        let ch = || unsafe { &mut *c };
        let mut m = 1i64;
        let p: *mut u8 = (&raw mut m).cast();
        assert_eq!(woken(), [], "a new end lets nobody go on");
        ch().push(p);
        ch().push(p);
        assert_eq!(woken(), [0]);
        assert!(ch().pop(p));
        assert_eq!(woken(), [1]);
        ch().detach().go();
        assert_eq!(woken(), [1]);
        assert!(!ch().pop(p));
        assert_eq!(woken(), [], "nothing to take");
        let mut timers = Heap::new();
        start_timer(c, &raw mut timers, 5);
        drop_end(0);
        drop_end(1);
        assert_eq!(woken(), [], "a pending timer is a sender");
        fire_due(&mut timers, 5);
        assert_eq!(woken(), [0]);
        drop_end(2);
        assert_eq!(woken(), [], "a `Receiver` is left");
        drop_end(3);
        assert_eq!(woken(), [1]);
        ch().close();
        assert_eq!(woken(), [0, 1]);
        let tx = end(c, true);
        agl_rt_end_drop(tx.cast());
        assert_eq!(woken(), [0], "the last `Sender` went");
    }

    /// Each test that counts releases has its own counter: tests run on
    /// threads at once.
    static RELEASED_EMPTY: core::sync::atomic::AtomicUsize =
        core::sync::atomic::AtomicUsize::new(0);
    static RELEASED_FULL: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

    extern "C" fn count_empty(_: *mut u8) {
        RELEASED_EMPTY.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }

    extern "C" fn count_full(_: *mut u8) {
        RELEASED_FULL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn an_empty_locked_slot_is_not_released_again() {
        let _serial = crate::count::serial();
        let v = 5i64;
        let c = agl_rt_locked((&raw const v).cast(), 8, Some(count_empty));
        // Marking the value as it goes in visits it once.
        let before = RELEASED_EMPTY.load(core::sync::atomic::Ordering::Relaxed);
        let mut out = 0i64;
        // SAFETY: a live cell, as below.
        let word = unsafe { &(*c).word };
        assert!(word.take());
        assert_eq!(take(c, true, (&raw mut out).cast()), OK);
        assert_eq!(out, 5);
        agl_rt_cell_drop(c.cast());
        assert_eq!(
            RELEASED_EMPTY.load(core::sync::atomic::Ordering::Relaxed),
            before
        );
        out = 6;
        assert!(!word.take(), "taken until the value is back");
        agl_rt_with_put(c, (&raw const out).cast());
        out = 0;
        std::thread_local! {
            static READ: std::cell::Cell<*const Word> =
                const { std::cell::Cell::new(core::ptr::null()) };
        }
        /// Stands for a new owner of the value at `v`: adds 10 to it, if the
        /// reader still has the cell.
        extern "C" fn own(v: *mut u8) {
            // SAFETY: the cell's word, and the slot below.
            unsafe { *v.cast::<i64>() += if (*READ.get()).take() { 0 } else { 10 } };
        }
        READ.set(word);
        assert_eq!(read(c, false, (&raw mut out).cast(), Some(own)), CANCELLED);
        assert_eq!(out, 0, "a cancelled read copies nothing");
        assert!(word.take());
        assert_eq!(read(c, true, (&raw mut out).cast(), Some(own)), OK);
        assert_eq!(out, 16, "the value put back, owned before the cell goes");
        assert!(word.take(), "a read gives the cell back");
    }

    #[test]
    fn a_full_locked_slot_is_released_once() {
        let _serial = crate::count::serial();
        let v = 5i64;
        let c = agl_rt_locked((&raw const v).cast(), 8, Some(count_full));
        let before = RELEASED_FULL.load(core::sync::atomic::Ordering::Relaxed);
        agl_rt_cell_drop(c.cast());
        agl_rt_cell_drop(c.cast());
        assert_eq!(
            RELEASED_FULL.load(core::sync::atomic::Ordering::Relaxed),
            before + 1
        );
    }

    /// `agl-llvm` `emit/chan.rs` and the `Arm` it lays out use these.
    #[test]
    fn status_codes_and_the_arm_layout_keep_the_numbers_the_emitter_uses() {
        assert_eq!((OK, CANCELLED, CLOSED, NONE), (0, 1, 2, 3));
        // `{ ptr, ptr, ptr, i32, i32, i32 }`
        assert_eq!(core::mem::size_of::<Arm>(), 40);
        assert_eq!(core::mem::offset_of!(Arm, send), 24);
        assert_eq!(core::mem::offset_of!(Arm, status), 28);
        assert_eq!(core::mem::offset_of!(Arm, index), 32);
    }

    #[test]
    fn a_waiter_s_report_names_its_channels() {
        let _g = crate::count::serial();
        let c = Chan::make(2, 1, 8, None);
        let d = Chan::make(5, 1, 8, None);
        let (rx, tx) = (end(c, false), end(d, true));
        let arm = |e: *mut End, send: i32| Arm {
            end: e,
            scope: core::ptr::null_mut(),
            slot: core::ptr::null_mut(),
            send,
            status: 0,
            index: 0,
        };
        let a = [arm(rx, 0), arm(tx, 1)];
        let text = |w: Wait| {
            let mut out = Vec::new();
            write_wait(w, &mut |b: &[u8]| out.extend_from_slice(b));
            String::from_utf8(out).unwrap()
        };
        assert_eq!(text(Wait::Recv(c)), "to receive on channel 2");
        assert_eq!(text(Wait::Send(d)), "to send on channel 5");
        assert_eq!(
            text(Wait::Select(a.as_ptr(), 2)),
            "to select: receive on channel 2, send on channel 5"
        );
        // NS-8: a network wait names what it waits for, not its channel.
        use crate::sim::net::NetWait;
        assert_eq!(
            text(Wait::Net(NetWait::Accept, c)),
            "to accept a connection"
        );
        assert_eq!(
            text(Wait::Net(NetWait::Read, d)),
            "to read from a connection"
        );
        assert_eq!(text(Wait::Net(NetWait::Http, d)), "for an HTTP response");
    }

    use crate::sched::{Moment, Next, SplitMix64, State, Tasks, decide};
    use crate::wake::Board;

    /// Channels and tasks under the real board, decisions and audit; the
    /// test says what the task a decision picks does.
    struct Lab {
        b: Box<Board>,
        tasks: Vec<Waiter>,
        nodes: Vec<*mut Node>,
        chans: Vec<(*mut Chan, *mut End, *mut End)>,
        order: Order,
        rng: SplitMix64,
    }

    struct Waiter {
        state: State<usize, usize>,
        wait: Wait,
        arms: Vec<Arm>,
        cancelled: bool,
    }

    impl Tasks for Vec<Waiter> {
        type Task = usize;
        type Group = usize;

        fn state(&self, n: *mut Node) -> State<usize, usize> {
            self[at(n)].state
        }

        fn set_ready(&mut self, n: *mut Node) {
            let t = &mut self[at(n)];
            grant(t.wait, n);
            t.state = State::Ready;
        }

        fn cancelled(&self, n: *mut Node, _: &Moment) -> bool {
            self[at(n)].cancelled
        }

        fn chan_ready(&self, n: *mut Node, _: &Moment) -> bool {
            let t = &self[at(n)];
            // SAFETY: a lab's channels are never freed.
            let ch = |c: *mut Chan| unsafe { &*c };
            t.cancelled
                || match t.wait {
                    Wait::Recv(c) => ch(c).turn_came(false, n),
                    Wait::Send(c) => ch(c).turn_came(true, n),
                    Wait::Cell(c) => Cell::handed_to(c, n),
                    _ => (t.arms.iter().enumerate()).any(|(i, a)| arm_came(a, i, n)),
                }
        }

        fn done(&self, _: usize) -> bool {
            false
        }
        fn was_cancelled(&self, _: usize) -> bool {
            false
        }
        fn cancel(&mut self, _: usize) {}
        fn par_over(&self, _: *mut Node) -> bool {
            false
        }
        fn all_done(&self, _: usize) -> bool {
            false
        }
        fn ended_in(&self, _: usize) -> usize {
            0
        }
        fn next_wake(&self, _: *mut Node, _: &Moment) -> Option<i64> {
            None
        }
    }

    fn at(n: *mut Node) -> usize {
        // SAFETY: a lab never frees a node.
        usize::try_from(unsafe { (*n).id }).unwrap()
    }

    impl Lab {
        /// `tasks` tasks, all running, and a channel of each capacity.
        fn new(order: Order, tasks: u64, caps: &[usize]) -> Lab {
            let mut b = Box::new(Board::new(order));
            let nodes: Vec<*mut Node> = (0..tasks)
                .map(|id| Box::into_raw(Box::new(Node::new(id))))
                .collect();
            for n in &nodes {
                b.add(*n);
            }
            let made = (caps.iter().zip(0..)).map(|(cap, id)| {
                let c = Chan::make(id, *cap, 8, None);
                // SAFETY: a fresh record.
                unsafe { (*c).order = order };
                (c, end(c, true), end(c, false))
            });
            Lab {
                b,
                tasks: (0..tasks)
                    .map(|_| Waiter {
                        state: State::Running,
                        wait: Wait::None,
                        arms: Vec::new(),
                        cancelled: false,
                    })
                    .collect(),
                nodes,
                chans: made.collect(),
                order,
                rng: SplitMix64::new(0),
            }
        }

        fn ch(&self, c: usize) -> &'static mut Chan {
            let c = self.chans[c].0;
            // SAFETY: never freed, and used for one call at a time.
            unsafe { &mut *c }
        }

        /// Task `t` parks in a `send` (else `recv`) on channel `c`.
        fn wait(&mut self, t: usize, c: usize, send: bool) {
            let c = self.chans[c].0;
            // SAFETY: a running task's node, and a record never freed.
            unsafe { Node::wait_on(self.nodes[t], waiters(c, send)) };
            self.park(t, if send { Wait::Send(c) } else { Wait::Recv(c) });
        }

        /// The arms of a `select` on each channel and side of `on`.
        fn arms(&self, on: &[(usize, bool)]) -> Vec<Arm> {
            on.iter()
                .map(|(c, send)| Arm {
                    end: if *send {
                        self.chans[*c].1
                    } else {
                        self.chans[*c].2
                    },
                    scope: core::ptr::null_mut(),
                    slot: core::ptr::null_mut(),
                    send: i32::from(*send),
                    status: 0,
                    index: 0,
                })
                .collect()
        }

        /// Task `t` parks in a `select`.
        fn select(&mut self, t: usize, on: &[(usize, bool)]) {
            self.tasks[t].arms = self.arms(on);
            let arms = self.tasks[t].arms.as_ptr();
            // SAFETY: as in `wait`; the arms stay until the next `select`.
            unsafe {
                Node::wait_on_each(self.nodes[t], on.len(), |i| arm_waiters(arms.add(i)));
            }
            self.park(t, Wait::Select(arms, on.len()));
        }

        fn park(&mut self, t: usize, wait: Wait) {
            self.tasks[t].state = State::Chan;
            self.tasks[t].wait = wait;
            if !has_nothing(wait) {
                self.b.park(self.nodes[t], false);
            }
        }

        /// The task a decision picks, back from its wait; none when each
        /// waits.
        fn next(&mut self) -> Option<usize> {
            let next = decide(
                &mut self.tasks,
                &mut self.b,
                &Moment::known(0),
                &mut self.rng,
            );
            let Next::Run(k, _) = next.expect("the audit finds nothing") else {
                return None;
            };
            let t = at(self.b.ready_at(k).unwrap());
            self.b.take(k);
            self.tasks[t].state = State::Running;
            left(core::mem::replace(&mut self.tasks[t].wait, Wait::None));
            Some(t)
        }

        /// The arms task `t`, just back from its `select`, may make.
        fn kept(&self, t: usize) -> Vec<usize> {
            (self.tasks[t].arms.iter().enumerate())
                .filter(|(i, a)| arm_takes(a, *i, Some(self.nodes[t])))
                .map(|(i, _)| i)
                .collect()
        }

        fn push(&self, c: usize, m: i64) {
            self.ch(c).push((&raw const m).cast());
        }

        fn pop(&self, c: usize) -> Option<i64> {
            let mut m = 0i64;
            self.ch(c).pop((&raw mut m).cast()).then_some(m)
        }
    }

    #[test]
    fn a_new_call_goes_behind_those_that_wait_and_one_woken_has_its_message() {
        let _g = crate::count::serial();
        let mut l = Lab::new(Order::Oldest, 4, &[4]);
        l.wait(1, 0, false);
        l.wait(2, 0, false);
        assert_eq!(l.next(), None);
        for m in [10, 11, 12] {
            l.push(0, m);
        }
        assert_eq!(l.next(), Some(1));
        assert!(l.ch(0).takes(false, true));
        assert_eq!(l.pop(0), Some(10));
        // Task 2 was woken and has not run, so a third goes behind it
        // though two messages are queued, and task 1 behind that.
        assert!(!l.ch(0).takes(false, false));
        let c = core::ptr::from_mut(l.ch(0));
        assert!(!has_nothing(Wait::Recv(c)), "so it is judged as it parks");
        l.wait(3, 0, false);
        l.wait(1, 0, false);
        for (t, m) in [(2, 11), (3, 12)] {
            assert_eq!(l.next(), Some(t));
            assert_eq!(l.pop(0), Some(m));
        }
        assert_eq!(l.next(), None);
        l.push(0, 13);
        assert_eq!(l.next(), Some(1));
        assert!(l.ch(0).takes(false, false), "nobody waits now");
    }

    #[test]
    fn free_places_go_to_the_senders_in_turn_and_all_go_once_it_is_closed() {
        let _g = crate::count::serial();
        let mut l = Lab::new(Order::Oldest, 5, &[2]);
        l.push(0, 0);
        l.push(0, 1);
        for t in 1..5 {
            l.wait(t, 0, true);
        }
        assert_eq!(l.next(), None);
        l.pop(0);
        assert_eq!(l.next(), Some(1));
        l.push(0, 2);
        assert_eq!(l.next(), None, "one place, one sender");
        l.pop(0);
        l.ch(0).close();
        assert!(l.ch(0).takes(true, false), "`Err(Closed)` for all");
        for t in 2..5 {
            assert_eq!(l.next(), Some(t));
        }
    }

    #[test]
    fn what_a_closed_channel_still_holds_goes_in_turn_and_then_all_wake() {
        let _g = crate::count::serial();
        for by_close in [true, false] {
            let mut l = Lab::new(Order::Oldest, 4, &[4]);
            for t in 1..4 {
                l.wait(t, 0, false);
            }
            assert_eq!(l.next(), None);
            l.push(0, 7);
            if by_close {
                l.ch(0).close();
            } else {
                agl_rt_end_drop(l.chans[0].1.cast());
            }
            assert_eq!(l.next(), Some(1));
            assert_eq!(l.b.ready_len(), 0, "none is woken for no message");
            assert!(!l.ch(0).takes(false, false), "nor may a new `recv` steal");
            assert_eq!(l.pop(0), Some(7));
            for t in [2, 3] {
                assert_eq!(l.next(), Some(t));
                assert!(l.ch(0).takes(false, true));
                assert_eq!(l.pop(0), None);
            }
        }
    }

    #[test]
    fn a_cancelled_waiter_passes_on_what_it_was_ahead_for() {
        let _g = crate::count::serial();
        for woken_first in [true, false] {
            let mut l = Lab::new(Order::Oldest, 4, &[4]);
            for t in 1..4 {
                l.wait(t, 0, false);
            }
            assert_eq!(l.next(), None);
            if woken_first {
                l.push(0, 7);
            }
            // As a scope's cancellation does.
            l.tasks[1].cancelled = true;
            l.b.rescan();
            if !woken_first {
                l.push(0, 7);
            }
            assert_eq!(l.next(), Some(1));
            assert_eq!(l.b.ready_len(), 0, "it may yet take it");
            // It takes nothing; the next in line does.
            assert_eq!(l.next(), Some(2));
            assert_eq!(l.pop(0), Some(7));
            assert_eq!(l.next(), None);
        }
    }

    /// Those that wait for a cell have it in turn, the word never free
    /// between, and one cancelled as it is handed the word passes that on.
    #[test]
    fn a_cell_goes_from_one_waiter_to_the_next_past_one_cancelled() {
        let _g = crate::count::serial();
        let v = 5i64;
        let c = agl_rt_locked((&raw const v).cast(), 8, None);
        // SAFETY: never freed.
        let word = unsafe { &(*c).word };
        let mut l = Lab::new(Order::Oldest, 4, &[]);
        assert!(word.take(), "task 0 has it");
        for t in 1..4 {
            assert!(!word.want());
            // SAFETY: a running task's node, and the live cell.
            unsafe { Node::wait_on(l.nodes[t], Cell::waiters(c)) };
            l.park(t, Wait::Cell(c));
        }
        assert_eq!(l.next(), None, "nobody has given it back");
        leave(c);
        assert!(!word.take(), "a new call does not go before task 1");
        // Task 1 is cancelled after it was handed the word.
        l.tasks[1].cancelled = true;
        l.b.rescan();
        assert_eq!(l.next(), Some(1));
        assert_eq!(l.next(), None);
        assert_eq!(Cell::arrived(c, l.nodes[1], true), Some(false));
        assert_eq!(l.next(), Some(2));
        assert_eq!(Cell::arrived(c, l.nodes[2], false), Some(true));
        assert_eq!(l.next(), None, "task 2 has it");
        leave(c);
        assert_eq!(l.next(), Some(3));
        assert_eq!(Cell::arrived(c, l.nodes[3], false), Some(true));
        // The last finds nobody and frees it.
        leave(c);
        assert!(word.take());
        // One cancelled while another has the word takes nothing from it.
        assert_eq!(Cell::arrived(c, l.nodes[1], true), Some(false));
        assert!(!word.take());
        assert_eq!(Cell::arrived(c, l.nodes[1], false), None, "waits on");
    }

    #[test]
    fn a_select_makes_an_arm_it_was_woken_for_and_passes_on_the_others() {
        let _g = crate::count::serial();
        let mut l = Lab::new(Order::Oldest, 5, &[1, 1, 1]);
        l.wait(4, 2, false);
        l.select(1, &[(0, false), (1, false), (2, false)]);
        l.wait(2, 1, false);
        l.wait(3, 0, false);
        assert_eq!(l.next(), None);
        for c in 0..3 {
            l.push(c, 7);
        }
        assert_eq!(l.next(), Some(1));
        assert_eq!(l.kept(1), [0, 1], "task 4 waited longer on the last");
        assert_eq!(l.pop(0), Some(7));
        assert_eq!(l.next(), Some(4));
        assert_eq!(l.next(), Some(2), "the arm it did not make");
        assert_eq!(l.next(), None);
        l.push(0, 8);
        assert_eq!(l.next(), Some(3));
        assert_eq!(l.pop(0), Some(8));
        // New to its arms, it goes behind who waits: on channel 1 nobody
        // does, and the message is still there.
        l.wait(3, 0, false);
        l.push(0, 9);
        let new = l.arms(&[(0, false), (1, false), (1, true)]);
        let can = |i: usize| arm_takes(&new[i], i, None);
        assert_eq!([can(0), can(1), can(2)], [false, true, false]);
    }

    #[test]
    fn a_select_that_waits_twice_on_a_channel_has_both_arms_for_one_message() {
        let _g = crate::count::serial();
        let mut l = Lab::new(Order::Oldest, 4, &[4]);
        l.select(1, &[(0, false), (0, false)]);
        l.wait(2, 0, false);
        l.wait(3, 0, false);
        assert_eq!(l.next(), None);
        l.push(0, 7);
        l.push(0, 8);
        assert_eq!(l.next(), Some(1));
        assert_eq!(l.kept(1), [0, 1]);
        assert_eq!(l.pop(0), Some(7));
        assert_eq!(l.next(), Some(2));
        assert_eq!(l.pop(0), Some(8));
        assert_eq!(l.next(), None);
        l.push(0, 9);
        assert_eq!(l.next(), Some(3));
    }

    #[test]
    fn a_simulated_channel_wakes_all_and_the_first_to_run_takes_it() {
        let _g = crate::count::serial();
        let mut l = Lab::new(Order::Drawn, 4, &[4]);
        for t in 1..4 {
            l.wait(t, 0, false);
        }
        assert_eq!(l.next(), None);
        l.push(0, 7);
        assert!(l.next().is_some());
        assert_eq!(l.b.ready_len(), 2, "the other two are ready as well");
        assert!(l.ch(0).takes(false, false), "and a new call may take it");
        assert_eq!(l.pop(0), Some(7));
        while l.next().is_some() {
            assert!(!l.ch(0).takes(false, true));
        }
    }

    /// Tasks that send, receive and select at random, some cancelled and
    /// some channels closed: every decision passes the audit, a task woken
    /// has what it was woken for, no message is lost or doubled, and when
    /// all wait none could go on.
    #[test]
    fn random_programs_lose_no_message_and_leave_nobody_waiting_in_vain() {
        let _g = crate::count::serial();
        for seed in 0..600u64 {
            let order = if seed % 4 == 3 {
                Order::Drawn
            } else {
                Order::Oldest
            };
            let mut dice = SplitMix64::new(seed);
            let caps = [1, 1 + dice.index(3), 1 + dice.index(40)];
            let tasks = 3 + dice.index(6);
            let mut l = Lab::new(order, tasks as u64, &caps);
            let (mut sent, mut got) = (0i64, Vec::new());
            // What each task is back from: `None` for a new call.
            let mut back = vec![false; tasks];
            let mut wants: Vec<Vec<(usize, bool)>> = vec![Vec::new(); tasks];
            for t in 0..tasks {
                l.tasks[t].state = State::Ready;
                l.b.go(l.nodes[t]);
            }
            let mut idle = false;
            for _ in 0..400 {
                let Some(t) = l.next() else {
                    idle = true;
                    break;
                };
                if l.tasks[t].cancelled {
                    // It ends.
                    l.b.end(l.nodes[t]);
                    l.tasks[t].state = State::Done;
                    continue;
                }
                // A turn is a few calls, the last of which parks or yields.
                for call in 0.. {
                    if !back[t] {
                        let on = 1 + dice.index(4) / 2;
                        wants[t] = (0..on)
                            .map(|_| (dice.index(3), dice.index(9) < 4))
                            .collect();
                        l.tasks[t].arms = l.arms(&wants[t]);
                    }
                    let one = wants[t].len() == 1;
                    let can: Vec<usize> = if one {
                        let (c, send) = wants[t][0];
                        l.ch(c)
                            .takes(send, back[t])
                            .then_some(0)
                            .into_iter()
                            .collect()
                    } else if back[t] {
                        l.kept(t)
                    } else {
                        (l.tasks[t].arms.iter().enumerate())
                            .filter(|(i, a)| arm_takes(a, *i, None))
                            .map(|(i, _)| i)
                            .collect()
                    };
                    if can.is_empty() {
                        assert!(!back[t] || order == Order::Drawn, "seed {seed}");
                        back[t] = true;
                        if one {
                            l.tasks[t].arms.clear();
                            let (c, send) = wants[t][0];
                            l.wait(t, c, send);
                        } else {
                            let on = wants[t].clone();
                            l.select(t, &on);
                        }
                        break;
                    }
                    back[t] = false;
                    let (c, send) = wants[t][can[dice.index(can.len())]];
                    if !send {
                        let left = l.ch(c).queued();
                        let m = l.pop(c);
                        assert_eq!(m.is_some(), left > 0, "seed {seed}");
                        got.extend(m);
                    } else if !l.ch(c).send_closed() {
                        assert!(l.ch(c).queued() < l.ch(c).cap, "seed {seed}");
                        l.push(c, sent);
                        sent += 1;
                    }
                    match dice.index(400) {
                        0 => l.ch(dice.index(3)).close(),
                        1..=4 => {
                            let other = dice.index(tasks);
                            if other != t && l.tasks[other].state != State::Done {
                                l.tasks[other].cancelled = true;
                                l.b.rescan();
                            }
                        }
                        _ => {}
                    }
                    if call > dice.index(33) {
                        l.tasks[t].state = State::Ready;
                        l.b.step_aside(l.nodes[t]);
                        break;
                    }
                }
            }
            if idle {
                for (t, w) in l.tasks.iter().enumerate() {
                    if w.state == State::Done {
                        continue;
                    }
                    for (c, send) in &wants[t] {
                        let ch = l.ch(*c);
                        let left = if *send { ch.cap - ch.len } else { ch.len };
                        assert!(left == 0 && !ch.closed, "seed {seed}, task {t}");
                    }
                }
            }
            for c in 0..3 {
                while let Some(m) = l.pop(c) {
                    got.push(m);
                }
            }
            got.sort_unstable();
            assert!(got.iter().copied().eq(0..sent), "seed {seed}");
        }
    }
}
