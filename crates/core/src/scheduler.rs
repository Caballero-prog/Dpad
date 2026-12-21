//! The event scheduler: the one clock of the whole system.
//!
//! Instead of asking every part "anything to do?" after every CPU instruction
//! (as v1 did), each part books an alarm: "wake me at cycle X". The CPU runs
//! straight to the next alarm, the alarm fires, the part does its work and
//! books its next alarm.
//!
//! Alarms due at the same cycle fire in the order they were booked, so a run
//! is always the same (the determinism test depends on it).

#![allow(dead_code)] // The CPU (milestone 2) and the hardware parts are the users.

use serde::{Deserialize, Serialize};

/// A point in time, in CPU cycles since power-on (16.78 MHz). A `u64` lasts
/// for about 35,000 years of play.
pub type Cycle = u64;

#[derive(Serialize, Deserialize)]
struct Entry<E> {
    at: Cycle,
    /// Booking order, to break ties between alarms due at the same cycle.
    seq: u64,
    event: E,
}

/// The clock plus the booked alarms. Generic over the event type so it can be
/// tested on its own.
#[derive(Serialize, Deserialize)]
pub struct Scheduler<E> {
    now: Cycle,
    next_seq: u64,
    /// Kept sorted soonest-last, so the next alarm is a cheap `pop`. There are
    /// only ever a handful of alarms, so a sorted `Vec` beats a heap here and
    /// makes cancelling simple.
    events: Vec<Entry<E>>,
}

impl<E> Default for Scheduler<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E> Scheduler<E> {
    pub fn new() -> Self {
        Self {
            now: 0,
            next_seq: 0,
            events: Vec::new(),
        }
    }

    /// The current cycle.
    pub fn now(&self) -> Cycle {
        self.now
    }

    /// Moves the clock forward. Called by the bus for every memory access, and
    /// for the CPU's internal cycles.
    pub fn advance(&mut self, cycles: u32) {
        self.now += u64::from(cycles);
    }

    /// Moves the clock forward by a long stretch (a halted CPU skipping to
    /// its next alarm).
    pub fn advance_by(&mut self, cycles: u64) {
        self.now += cycles;
    }

    /// Moves the clock back to `at`, which must be no earlier than when the
    /// last alarms fired: for work done at once whose time passes afterwards.
    pub fn rewind_to(&mut self, at: Cycle) {
        debug_assert!(at <= self.now);
        self.now = at;
    }

    /// Books `event` to fire `delay` cycles from now.
    pub fn schedule(&mut self, delay: u64, event: E) {
        self.schedule_at(self.now + delay, event);
    }

    /// Books `event` to fire at cycle `at`. A time in the past fires at the
    /// next [`pop_due`](Self::pop_due).
    pub fn schedule_at(&mut self, at: Cycle, event: E) {
        let seq = self.next_seq;
        self.next_seq += 1;
        // Soonest-last order, so the list is sorted by (at, seq) descending.
        // The new entry goes after everything with a larger key. Entries
        // booked earlier at the same cycle have a smaller seq, so they stay
        // behind the new one (nearer the end) and fire first.
        let key = (at, seq);
        let index = self.events.partition_point(|e| (e.at, e.seq) > key);
        self.events.insert(index, Entry { at, seq, event });
    }

    /// Removes every booked alarm the test matches, e.g. a timer's overflow
    /// when the game stops that timer.
    pub fn cancel(&mut self, mut matches: impl FnMut(&E) -> bool) {
        self.events.retain(|e| !matches(&e.event));
    }

    /// When the next alarm is due, if any is booked.
    pub fn next_at(&self) -> Option<Cycle> {
        self.events.last().map(|e| e.at)
    }

    /// Takes the next alarm if it is due (at or before now), with the cycle it
    /// was due at. `now() - due` says how late it fired, which handlers use to
    /// book their next alarm without drifting.
    pub fn pop_due(&mut self) -> Option<(E, Cycle)> {
        if self.events.last()?.at <= self.now {
            let entry = self.events.pop()?;
            Some((entry.event, entry.at))
        } else {
            None
        }
    }

    /// How many alarms are booked.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq, Clone, Copy)]
    enum Ev {
        A,
        B,
        C,
        Timer(u8),
    }

    fn drain(s: &mut Scheduler<Ev>) -> Vec<(Ev, Cycle)> {
        std::iter::from_fn(|| s.pop_due()).collect()
    }

    #[test]
    fn fires_in_time_order_whatever_the_booking_order() {
        let mut s = Scheduler::new();
        s.schedule(30, Ev::C);
        s.schedule(10, Ev::A);
        s.schedule(20, Ev::B);
        assert_eq!(s.next_at(), Some(10));
        s.advance(100);
        assert_eq!(drain(&mut s), [(Ev::A, 10), (Ev::B, 20), (Ev::C, 30)]);
        assert!(s.is_empty());
    }

    #[test]
    fn same_cycle_fires_in_booking_order() {
        let mut s = Scheduler::new();
        s.schedule(5, Ev::B);
        s.schedule(5, Ev::A);
        s.schedule(5, Ev::C);
        s.advance(5);
        assert_eq!(drain(&mut s), [(Ev::B, 5), (Ev::A, 5), (Ev::C, 5)]);
    }

    #[test]
    fn nothing_fires_before_its_cycle() {
        let mut s = Scheduler::new();
        s.schedule(10, Ev::A);
        s.advance(9);
        assert_eq!(s.pop_due(), None);
        s.advance(1);
        assert_eq!(s.pop_due(), Some((Ev::A, 10)));
    }

    #[test]
    fn reports_the_due_cycle_when_fired_late() {
        let mut s = Scheduler::new();
        s.schedule(10, Ev::A);
        s.advance(14); // e.g. a slow instruction ran past the alarm
        let (_, due) = s.pop_due().unwrap();
        assert_eq!(s.now() - due, 4);
    }

    #[test]
    fn delay_counts_from_now() {
        let mut s = Scheduler::new();
        s.advance(1000);
        s.schedule(8, Ev::A);
        assert_eq!(s.next_at(), Some(1008));
    }

    #[test]
    fn past_alarms_fire_immediately() {
        let mut s = Scheduler::new();
        s.advance(50);
        s.schedule_at(20, Ev::A);
        assert_eq!(s.pop_due(), Some((Ev::A, 20)));
    }

    #[test]
    fn cancel_removes_only_matching_alarms() {
        let mut s = Scheduler::new();
        s.schedule(10, Ev::Timer(0));
        s.schedule(20, Ev::Timer(1));
        s.schedule(30, Ev::A);
        s.schedule(40, Ev::Timer(0));
        s.cancel(|e| *e == Ev::Timer(0));
        s.advance(100);
        assert_eq!(drain(&mut s), [(Ev::Timer(1), 20), (Ev::A, 30)]);
    }

    #[test]
    fn handler_can_rebook_without_drift() {
        // A part that fires every 100 cycles books its next alarm from the due
        // cycle, not from "now", so lateness doesn't accumulate.
        let mut s = Scheduler::new();
        s.schedule(100, Ev::A);
        let mut fired = Vec::new();
        for _ in 0..3 {
            s.advance(103);
            while let Some((ev, due)) = s.pop_due() {
                fired.push(due);
                s.schedule_at(due + 100, ev);
            }
        }
        assert_eq!(fired, [100, 200, 300]);
    }
}
