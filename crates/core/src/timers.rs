//! The four timers (GBATEK, "Timer Registers").
//!
//! Each timer is a 16-bit counter that counts up from its reload value. When
//! it passes `0xFFFF` it overflows: it starts again from the reload value,
//! can request an interrupt, and makes the next timer count once if that one
//! is in count-up ("cascade") mode. Sound (milestone 8) also listens to
//! timers 0 and 1.
//!
//! Registers, per timer `i` at `0x0400_0100 + 4i`:
//! - `TMxCNT_L`: writes set the reload value; reads return the counter.
//! - `TMxCNT_H`: bits 0–1 prescaler (count every 1, 64, 256 or 1024
//!   cycles), bit 2 count-up (not for timer 0), bit 6 IRQ, bit 7 enable.
//!
//! **Timers don't tick.** A running timer remembers its counter and the cycle
//! it had that value; a read works the current value out from the clock, and
//! the overflow is one scheduler alarm. A cascaded timer has no alarm: it
//! only moves when the timer before it overflows.
//!
//! The prescaler is taken to run freely off the system clock (as mGBA models
//! it), so a timer at 1/64 ticks on cycles that are multiples of 64, however
//! long ago it was started. The 1–2 cycle delay before a newly started timer
//! counts is not modelled.

use crate::Event;
use crate::bus::irq;
use crate::scheduler::{Cycle, Scheduler};
use serde::{Deserialize, Serialize};

// TMxCNT_H bits.
const COUNT_UP: u16 = 1 << 2;
const IRQ_ON: u16 = 1 << 6;
const ENABLE: u16 = 1 << 7;
/// The bits that exist; the rest read back as 0.
const CONTROL_MASK: u16 = 0x00C7;

/// The prescaler settings as shifts: every 1, 64, 256 or 1024 cycles.
const PRESCALER_SHIFT: [u32; 4] = [0, 6, 8, 10];

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Timer {
    reload: u16,
    control: u16,
    /// The counter at cycle `since` (the current value if it isn't running).
    counter: u16,
    since: Cycle,
}

impl Timer {
    fn enabled(&self) -> bool {
        self.control & ENABLE != 0
    }

    fn shift(&self) -> u32 {
        PRESCALER_SHIFT[usize::from(self.control & 3)]
    }

    /// Ticks from `since` to `now`: the prescaler boundaries passed.
    fn ticks(&self, now: Cycle) -> u64 {
        (now >> self.shift()) - (self.since >> self.shift())
    }

    /// The cycle the counter passes `0xFFFF`.
    fn overflow_at(&self) -> Cycle {
        let ticks_left = 0x1_0000 - u64::from(self.counter);
        ((self.since >> self.shift()) + ticks_left) << self.shift()
    }
}

#[derive(Serialize, Deserialize)]
pub struct Timers {
    timers: [Timer; 4],
}

impl Timers {
    pub fn new() -> Self {
        Self {
            timers: [Timer::default(); 4],
        }
    }

    /// Whether timer `i` counts by itself (enabled and not cascaded).
    fn running(&self, i: usize) -> bool {
        let t = &self.timers[i];
        t.enabled() && !(i > 0 && t.control & COUNT_UP != 0)
    }

    /// The counter of timer `i` at cycle `now` (`TMxCNT_L` reads).
    pub fn counter(&self, i: usize, now: Cycle) -> u16 {
        let t = &self.timers[i];
        if !self.running(i) {
            return t.counter;
        }
        let value = u64::from(t.counter) + t.ticks(now);
        if value <= 0xFFFF {
            return value as u16;
        }
        // Read a few cycles after an overflow whose alarm hasn't fired yet
        // (it fires after the current instruction): work out the wrap.
        let period = 0x1_0000 - u64::from(t.reload);
        (u64::from(t.reload) + (value - 0x1_0000) % period) as u16
    }

    pub fn control(&self, i: usize) -> u16 {
        self.timers[i].control
    }

    pub fn reload(&self, i: usize) -> u16 {
        self.timers[i].reload
    }

    /// `TMxCNT_L` writes: the next start or overflow loads this value; the
    /// running counter doesn't change.
    pub fn write_reload(&mut self, i: usize, value: u16) {
        self.timers[i].reload = value;
    }

    /// `TMxCNT_H` writes. Starting a timer loads its reload value; stopping
    /// it freezes the counter; changing the settings of a running timer
    /// carries on from its current value.
    pub fn write_control(&mut self, i: usize, value: u16, scheduler: &mut Scheduler<Event>) {
        let now = scheduler.now();
        let counter = self.counter(i, now);
        scheduler.cancel(|e| *e == Event::TimerOverflow(i as u8));

        let t = &mut self.timers[i];
        let was_enabled = t.enabled();
        t.control = value & CONTROL_MASK;
        t.counter = if !was_enabled && t.enabled() {
            t.reload
        } else {
            counter
        };
        t.since = now;
        self.book_overflow(i, scheduler);
    }

    /// Books the overflow alarm of timer `i`, if it counts by itself.
    fn book_overflow(&self, i: usize, scheduler: &mut Scheduler<Event>) {
        if self.running(i) {
            scheduler.schedule_at(self.timers[i].overflow_at(), Event::TimerOverflow(i as u8));
        }
    }

    /// Timer `i`'s overflow alarm fired (it was due at `due`). Returns the
    /// interrupts to request, and which timers overflowed (one bit each:
    /// this one, and any cascaded ones it made overflow). Sound listens to
    /// timers 0 and 1.
    pub fn overflow(
        &mut self,
        i: usize,
        due: Cycle,
        scheduler: &mut Scheduler<Event>,
    ) -> (u16, u8) {
        let t = &mut self.timers[i];
        t.counter = t.reload;
        t.since = due;
        self.book_overflow(i, scheduler);
        let mut overflowed = 0;
        let irqs = self.overflowed(i, &mut overflowed);
        (irqs, overflowed)
    }

    /// Timer `i` just overflowed: its interrupt, and one count for the next
    /// timer if that one is cascaded (which may overflow in turn).
    fn overflowed(&mut self, i: usize, overflowed: &mut u8) -> u16 {
        *overflowed |= 1 << i;
        let mut irqs = 0;
        if self.timers[i].control & IRQ_ON != 0 {
            irqs |= irq::TIMER0 << i;
        }
        if i < 3 {
            let next = &mut self.timers[i + 1];
            if next.enabled() && next.control & COUNT_UP != 0 {
                if next.counter == 0xFFFF {
                    next.counter = next.reload;
                    irqs |= self.overflowed(i + 1, overflowed);
                } else {
                    next.counter += 1;
                }
            }
        }
        irqs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fires every due overflow, like `Gba::handle_events`; returns the IRQs.
    fn fire(timers: &mut Timers, s: &mut Scheduler<Event>) -> u16 {
        let mut irqs = 0;
        while let Some((Event::TimerOverflow(i), due)) = s.pop_due() {
            irqs |= timers.overflow(usize::from(i), due, s).0;
        }
        irqs
    }

    #[test]
    fn counts_from_the_reload_value_without_ticking() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_reload(0, 0xFF00);
        t.write_control(0, ENABLE, &mut s);
        assert_eq!(t.counter(0, 0), 0xFF00);
        assert_eq!(t.counter(0, 0x80), 0xFF80);
        assert_eq!(s.next_at(), Some(0x100), "the overflow is one alarm");
    }

    #[test]
    fn prescaler_ticks_on_multiples_of_its_period() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        s.advance(100);
        t.write_control(0, ENABLE | 1, &mut s); // every 64 cycles
        assert_eq!(t.counter(0, 127), 0);
        assert_eq!(t.counter(0, 128), 1);
        assert_eq!(t.counter(0, 128 + 64 * 10), 11);
    }

    #[test]
    fn overflow_reloads_requests_its_irq_and_books_the_next_without_drift() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_reload(2, 0xFFF0);
        t.write_control(2, ENABLE | IRQ_ON, &mut s);
        s.advance(19); // the alarm was due at 16; it fires late
        assert_eq!(
            t.counter(2, s.now()),
            0xFFF3,
            "a read before the alarm fires sees the wrap"
        );
        assert_eq!(fire(&mut t, &mut s), irq::TIMER0 << 2);
        assert_eq!(t.counter(2, s.now()), 0xFFF3);
        assert_eq!(s.next_at(), Some(32), "booked from the due cycle");
    }

    #[test]
    fn no_irq_unless_asked() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_reload(0, 0xFFFF);
        t.write_control(0, ENABLE, &mut s);
        s.advance(1);
        assert_eq!(fire(&mut t, &mut s), 0);
    }

    #[test]
    fn cascade_counts_the_previous_timers_overflows() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        // Timer 0 overflows every 4 cycles; timer 1 counts those and
        // overflows every 3 of them (reload 0xFFFD); timer 2 counts timer 1.
        t.write_reload(0, 0xFFFC);
        t.write_reload(1, 0xFFFD);
        t.write_control(1, ENABLE | COUNT_UP | IRQ_ON, &mut s);
        t.write_control(2, ENABLE | COUNT_UP, &mut s);
        t.write_control(0, ENABLE, &mut s);
        assert_eq!(s.len(), 1, "cascaded timers book no alarm");

        let mut irqs = 0;
        for _ in 0..8 {
            s.advance(4);
            irqs |= fire(&mut t, &mut s);
        }
        // 8 overflows of timer 0: timer 1 overflowed twice (after 3 and 6)
        // and has counted 2 more; timer 2 counted those 2 overflows.
        assert_eq!(t.counter(1, s.now()), 0xFFFF);
        assert_eq!(t.counter(2, s.now()), 2);
        assert_eq!(irqs, irq::TIMER0 << 1, "only timer 1 asked for an IRQ");
    }

    #[test]
    fn overflow_reports_cascaded_overflows_too() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_reload(0, 0xFFFF);
        t.write_reload(1, 0xFFFF);
        t.write_control(1, ENABLE | COUNT_UP, &mut s);
        t.write_control(0, ENABLE, &mut s);
        s.advance(1);
        let (Event::TimerOverflow(0), due) = s.pop_due().unwrap() else {
            panic!("timer 0's alarm")
        };
        assert_eq!(
            t.overflow(0, due, &mut s).1,
            0b11,
            "timer 0, and timer 1 through it"
        );
    }

    #[test]
    fn timer_0_ignores_count_up() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_control(0, ENABLE | COUNT_UP, &mut s);
        assert_eq!(t.counter(0, 10), 10);
    }

    #[test]
    fn stopping_freezes_and_restarting_reloads() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_reload(0, 0x1000);
        t.write_control(0, ENABLE, &mut s);
        s.advance(50);
        t.write_control(0, 0, &mut s);
        assert!(s.is_empty(), "the overflow alarm is cancelled");
        assert_eq!(t.counter(0, 500), 0x1032, "frozen");

        t.write_reload(0, 0x2000); // a new reload doesn't touch the counter...
        assert_eq!(t.counter(0, 500), 0x1032);
        t.write_control(0, ENABLE, &mut s); // ...until the timer starts again
        assert_eq!(t.counter(0, s.now()), 0x2000);
    }

    #[test]
    fn changing_the_prescaler_carries_on_from_the_current_value() {
        let mut t = Timers::new();
        let mut s = Scheduler::new();
        t.write_control(0, ENABLE, &mut s);
        s.advance(64);
        t.write_control(0, ENABLE | 1, &mut s); // now every 64 cycles
        assert_eq!(t.counter(0, s.now()), 64);
        assert_eq!(t.counter(0, 128), 65);
    }
}
