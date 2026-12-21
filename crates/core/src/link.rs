//! The link cable between two GBAs (GBATEK, "SIO Multi-Player Mode").
//!
//! Only the mode Pokémon uses for its cable: every GBA puts a halfword in
//! `SIOMLT_SEND`, the parent starts a transfer, and a moment later all of
//! them have everyone's halfword in `SIOMULTI0`–`3`, with an interrupt.
//!
//! A [`Link`] runs both GBAs in step: always the one that is behind, one
//! instruction (or stretch of halted time) at a time. Both run in one
//! program, so the same buttons always give the same result.
//!
//! Without a [`Cable`] in it the bus treats these registers as plain memory,
//! so a game played alone isn't changed by any of this. The cable isn't part
//! of a save state either.
//!
//! Registers:
//! - `SIOMULTI0`–`3` (`0x120`–`0x127`): what each GBA sent; `0xFFFF` if none.
//! - `SIOCNT` (`0x128`): bits 0–1 speed, 2 this is a child, 3 everyone is
//!   ready, 4–5 this GBA's number (known after a transfer), 7 start/busy,
//!   12–13 mode (2 = multi-player), 14 interrupt.
//! - `SIOMLT_SEND` (`0x12A`): what to send next.
//! - `RCNT` (`0x134`): bit 15 must be 0.

use crate::Gba;
use crate::scheduler::Cycle;

pub(crate) const REG_MULTI: usize = 0x120;
pub(crate) const REG_CNT: usize = 0x128;
pub(crate) const REG_SEND: usize = 0x12A;
pub(crate) const REG_RCNT: usize = 0x134;

const CHILD: u8 = 1 << 2;
const READY: u8 = 1 << 3;
pub(crate) const START: u8 = 1 << 7;
/// In `SIOCNT`'s high byte: the mode, and the interrupt.
const MODE: u8 = 0b11 << 4;
const MULTI_PLAYER: u8 = 0b10 << 4;
pub(crate) const IRQ_ON: u8 = 1 << 6;

/// What a transfer between two GBAs takes in cycles, by speed (9600, 38400,
/// 57600 and 115200 bits a second). The numbers mGBA uses.
const TRANSFER_CYCLES: [Cycle; 4] = [63_427, 16_241, 10_998, 5_755];

/// How far one GBA may run ahead of the other (see [`Link::run_until`]):
/// less than the shortest transfer, so a transfer never starts in the past
/// of the one ahead.
const AHEAD: Cycle = 1024;
const _: () = assert!(AHEAD < TRANSFER_CYCLES[3]);

/// One GBA's end of the cable.
pub(crate) struct Cable {
    /// 0 is the parent.
    id: u8,
    /// The other GBA is in multi-player mode too.
    other_ready: bool,
    /// The game asked to start a transfer.
    start: bool,
    /// What the transfer going on will bring.
    coming: Option<[u16; 4]>,
    /// There has been a transfer, so the GBA knows its number.
    numbered: bool,
}

impl Cable {
    fn new(id: u8) -> Self {
        Self {
            id,
            other_ready: false,
            start: false,
            coming: None,
            numbered: false,
        }
    }

    /// `SIOCNT`'s low byte in multi-player mode; `written` is what the game
    /// wrote there.
    pub fn control(&self, written: u8) -> u8 {
        let flag = |on: bool, bit: u8| if on { bit } else { 0 };
        written & 0b11
            | flag(self.id != 0, CHILD)
            | flag(self.other_ready, READY)
            | flag(self.numbered, self.id << 4)
            | flag(self.start || self.coming.is_some(), START)
    }

    /// The game wrote the start bit. Only the parent can start.
    pub fn ask_start(&mut self) {
        self.start = self.id == 0 && self.coming.is_none();
    }

    /// The transfer is over: what it brought.
    pub fn finish(&mut self) -> Option<[u16; 4]> {
        self.numbered |= self.coming.is_some();
        self.coming.take()
    }
}

/// Whether `SIOCNT` and `RCNT` (their high bytes) choose multi-player mode.
pub(crate) fn multi_player(cnt_high: u8, rcnt_high: u8) -> bool {
    cnt_high & MODE == MULTI_PLAYER && rcnt_high & 0x80 == 0
}

/// Two GBAs with a cable between them. The first is the parent.
pub struct Link {
    gbas: [Gba; 2],
    /// Each GBA's clock when the cable went in: they may have run for
    /// different times before.
    plugged_in: [Cycle; 2],
}

impl Link {
    /// Plugs the cable into both.
    pub fn new(parent: Gba, child: Gba) -> Self {
        let mut gbas = [parent, child];
        for (id, gba) in gbas.iter_mut().enumerate() {
            gba.bus.cable = Some(Cable::new(id as u8));
        }
        let plugged_in = [0, 1].map(|i: usize| gbas[i].cycles());
        let mut link = Self { gbas, plugged_in };
        link.tell_ready();
        link
    }

    /// Pulls the cable out, and gives both GBAs back.
    pub fn unplug(mut self) -> [Gba; 2] {
        for gba in &mut self.gbas {
            gba.bus.cable = None;
        }
        self.gbas
    }

    pub fn gba(&self, i: usize) -> &Gba {
        &self.gbas[i]
    }

    /// For the buttons, the sound and so on. To let time pass, use
    /// [`Link::run_until`].
    pub fn gba_mut(&mut self, i: usize) -> &mut Gba {
        &mut self.gbas[i]
    }

    /// Cycles since the cable went in, by GBA `i`'s clock.
    pub fn time(&self, i: usize) -> Cycle {
        self.gbas[i].cycles() - self.plugged_in[i]
    }

    /// Runs both until that many cycles since the cable went in.
    ///
    /// The one behind runs a stretch at a time, at most [`AHEAD`] cycles past
    /// the other: one instruction at a time each was too slow for two games
    /// at full speed. A start of a transfer ends the stretch at once, and as
    /// a transfer takes longer than [`AHEAD`], the other always sees it in
    /// time.
    pub fn run_until(&mut self, time: Cycle) {
        loop {
            let behind = usize::from(self.time(1) < self.time(0));
            if self.time(behind) >= time {
                return;
            }
            let until = time.min(self.time(1 - behind) + AHEAD);
            while self.time(behind) < until {
                self.gbas[behind].step();
                if behind == 0 && self.cable(0).start {
                    break;
                }
            }
            self.tell_ready();
            self.start_transfer();
        }
    }

    /// Each GBA sees whether the other is in multi-player mode.
    fn tell_ready(&mut self) {
        for i in 0..2 {
            let ready = self.gbas[1 - i].bus.multi_player();
            self.cable(i).other_ready = ready;
        }
    }

    /// Starts the transfer the parent asked for, if it did. A child that
    /// isn't listening takes no part: it counts as having sent `0xFFFF`.
    fn start_transfer(&mut self) {
        // One asked for in another mode is forgotten.
        let asked = std::mem::take(&mut self.cable(0).start);
        if !asked || !self.gbas[0].bus.multi_player() {
            return;
        }
        let mut sent = [0xFFFF; 4];
        let listening = [true, self.gbas[1].bus.multi_player()];
        let end = self.time(0) + TRANSFER_CYCLES[self.gbas[0].bus.link_speed()];
        for i in (0..2).filter(|&i| listening[i]) {
            sent[i] = self.gbas[i].bus.link_send();
        }
        for i in (0..2).filter(|&i| listening[i]) {
            self.cable(i).coming = Some(sent);
            let at = self.plugged_in[i] + end;
            self.gbas[i].bus.begin_transfer(at);
        }
    }

    fn cable(&mut self, i: usize) -> &mut Cable {
        self.gbas[i].bus.cable.as_mut().expect("plugged in")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both GBAs run this same program, as in two copies of one game. It
    /// waits until the other is ready, sends `0x1234` as the parent or
    /// `0xABCD` as the child, waits for the serial interrupt's flag, and
    /// keeps what came at the start of IWRAM.
    const EXCHANGE: [u32; 34] = [
        0xE3A0_0301, // mov   r0, #0x04000000
        0xE280_1E12, // add   r1, r0, #0x120
        0xE3A0_2000, // mov   r2, #0
        0xE1C1_21B4, // strh  r2, [r1, #0x14]   RCNT
        0xE3A0_2A06, // mov   r2, #0x6000
        0xE382_2003, // orr   r2, r2, #3
        0xE1C1_20B8, // strh  r2, [r1, #8]      SIOCNT: multi-player, 115200
        0xE1D1_30B8, // ldrh  r3, [r1, #8]
        0xE313_0008, // tst   r3, #8            everyone ready?
        0x0AFF_FFFC, // beq   (two back)
        0xE313_0004, // tst   r3, #4            a child?
        0xE3A0_4C12, // mov   r4, #0x1200
        0xE384_4034, // orr   r4, r4, #0x34
        0x13A0_4CAB, // movne r4, #0xAB00
        0x1384_40CD, // orrne r4, r4, #0xCD
        0xE1C1_40BA, // strh  r4, [r1, #0xA]    SIOMLT_SEND
        0xE3A0_5A01, // mov   r5, #0x1000       give the other time for that
        0xE255_5001, // subs  r5, r5, #1
        0x1AFF_FFFD, // bne   (one back)
        0xE313_0004, // tst   r3, #4
        0x0382_2080, // orreq r2, r2, #0x80
        0x01C1_20B8, // strheq r2, [r1, #8]     the parent starts
        0xE280_6C02, // add   r6, r0, #0x200
        0xE1D6_70B2, // ldrh  r7, [r6, #2]      IF
        0xE317_0080, // tst   r7, #0x80
        0x0AFF_FFFC, // beq   (two back)
        0xE3A0_8403, // mov   r8, #0x03000000
        0xE591_9000, // ldr   r9, [r1]          SIOMULTI0 and 1
        0xE588_9000, // str   r9, [r8]
        0xE591_9004, // ldr   r9, [r1, #4]      SIOMULTI2 and 3
        0xE588_9004, // str   r9, [r8, #4]
        0xE1D1_90B8, // ldrh  r9, [r1, #8]      SIOCNT
        0xE588_9008, // str   r9, [r8, #8]
        0xEAFF_FFFE, // b     here
    ];
    const LOOP: [u32; 1] = [0xEAFF_FFFE]; // b here
    const KEPT: u32 = 0x0300_0000;

    fn gba(program: &[u32]) -> Gba {
        let mut rom = vec![0; 0xC0];
        rom[..4].copy_from_slice(&0xEA00_002E_u32.to_le_bytes()); // b 0xC0
        rom[0xB2] = 0x96; // every GBA ROM has this
        rom.extend(program.iter().flat_map(|word| word.to_le_bytes()));
        Gba::new(rom).unwrap()
    }

    fn kept(gba: &Gba) -> [u32; 3] {
        [0, 4, 8].map(|at| gba.peek32(KEPT + at))
    }

    #[test]
    fn each_gets_the_number_the_other_sent() {
        let mut link = Link::new(gba(&EXCHANGE), gba(&EXCHANGE));
        link.run_until(1_000_000);
        // Everyone ready, not busy any more; the child is number 1.
        assert_eq!(kept(link.gba(0)), [0xABCD_1234, 0xFFFF_FFFF, 0x600B]);
        assert_eq!(kept(link.gba(1)), [0xABCD_1234, 0xFFFF_FFFF, 0x601F]);
    }

    #[test]
    fn one_may_have_run_for_longer_before() {
        for longer in 0..2 {
            let mut gbas = [gba(&EXCHANGE), gba(&EXCHANGE)];
            for _ in 0..5 {
                gbas[longer].run_frame();
            }
            assert_eq!(kept(&gbas[longer]), [0; 3], "alone it waits");
            let [parent, child] = gbas;
            let mut link = Link::new(parent, child);
            link.run_until(1_000_000);
            assert_eq!(kept(link.gba(0))[0], 0xABCD_1234);
            assert_eq!(kept(link.gba(1))[0], 0xABCD_1234);
        }
    }

    #[test]
    fn the_same_every_time() {
        let run = || {
            let mut link = Link::new(gba(&EXCHANGE), gba(&EXCHANGE));
            link.run_until(1_000_000);
            link.unplug().map(|gba| gba.save_state())
        };
        assert!(run() == run());
    }

    #[test]
    fn a_game_that_does_not_listen_is_left_alone() {
        let mut link = Link::new(gba(&EXCHANGE), gba(&LOOP));
        link.run_until(1_000_000);
        assert_eq!(kept(link.gba(0)), [0; 3], "never ready");
    }

    /// Puts the parent and the child in multi-player mode by hand.
    fn both_ready() -> Link {
        let mut link = Link::new(gba(&LOOP), gba(&LOOP));
        for i in 0..2 {
            link.gba_mut(i).bus.poke16(0x0400_0128, 0x6003);
            link.gba_mut(i)
                .bus
                .poke16(0x0400_012A, 0x1111 * (i as u16 + 1));
        }
        link.tell_ready();
        link
    }

    #[test]
    fn a_transfer_takes_its_time() {
        let mut link = both_ready();
        link.gba_mut(0).bus.poke16(0x0400_0128, 0x6083);
        link.start_transfer();
        let busy = |link: &Link, i| link.gba(i).peek16(0x0400_0128) & 0x80 != 0;
        link.run_until(5_700);
        assert!(busy(&link, 0) && busy(&link, 1));
        assert_eq!(link.gba(1).peek16(0x0400_0120), 0xFFFF, "nothing yet");
        link.run_until(5_800);
        assert!(!busy(&link, 0) && !busy(&link, 1));
        assert_eq!(link.gba(0).peek16(0x0400_0122), 0x2222);
        assert_eq!(link.gba(1).peek16(0x0400_0120), 0x1111);
    }

    #[test]
    fn a_child_cannot_start() {
        let mut link = both_ready();
        link.gba_mut(1).bus.poke16(0x0400_0128, 0x6083);
        link.run_until(20_000);
        assert_eq!(link.gba(1).peek16(0x0400_0128), 0x600F, "a child, ready");
        assert_eq!(link.gba(0).peek16(0x0400_0122), 0, "nothing came");
    }

    #[test]
    fn a_start_in_another_mode_is_forgotten() {
        let mut link = both_ready();
        link.gba_mut(0).bus.poke16(0x0400_0128, 0x0083);
        link.run_until(1_000);
        link.gba_mut(0).bus.poke16(0x0400_0128, 0x6003);
        link.run_until(20_000);
        assert_eq!(link.gba(0).peek16(0x0400_0122), 0, "nothing came");
    }

    #[test]
    fn pulling_the_cable_out_ends_it() {
        let mut link = both_ready();
        link.gba_mut(0).bus.poke16(0x0400_0128, 0x6083);
        link.run_until(1_000);
        let [mut parent, _] = link.unplug();
        parent.run_frame();
        assert_eq!(parent.peek16(0x0400_0122), 0xFFFF);
    }
}
