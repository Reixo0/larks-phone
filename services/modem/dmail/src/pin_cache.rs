//! The SIM PIN, kept in RAM for one boot so a restarted modem gets its SIM
//! unlocked again without asking the user.
//!
//! A modem restart (a crash with recovery on) power-cycles the SIM, which
//! then wants PIN1 again. Android caches the PIN only for an unattended
//! reboot; this goes further, so it copies Android's guards and adds one:
//! the same slot and card (ICCID), the SIM asking for PIN1 (not blocked),
//! every try left, and one attempt only. A failed attempt, another card or
//! another slot forgets the PIN. Nothing goes to disk: a reboot asks again.

use std::sync::atomic::{Ordering, compiler_fence};

/// PIN1 tries a SIM starts with (TS 31.101); a replay never spends one of
/// fewer.
pub const FULL_TRIES: u8 = 3;

pub struct CachedPin {
    pin: Vec<u8>,
    iccid: Vec<u8>,
    slot: u8,
}

impl CachedPin {
    pub fn new(pin: &[u8], iccid: Vec<u8>, slot: u8) -> Self {
        CachedPin {
            pin: pin.to_vec(),
            iccid,
            slot,
        }
    }

    pub fn pin(&self) -> &[u8] {
        &self.pin
    }

    /// Whether the PIN may go to the SIM now: why not, if it may not.
    pub fn may_replay(
        &self,
        slot: u8,
        iccid: Option<&[u8]>,
        pin_required: bool,
        tries_left: u8,
    ) -> Result<(), &'static str> {
        if slot != self.slot {
            return Err("another slot");
        }
        match iccid {
            None => return Err("the card's ICCID could not be read"),
            Some(id) if id.is_empty() || id != self.iccid.as_slice() => {
                return Err("another card");
            }
            Some(_) => {}
        }
        if !pin_required {
            return Err("the SIM does not ask for its PIN");
        }
        if tries_left < FULL_TRIES {
            return Err("a try was already spent");
        }
        Ok(())
    }
}

impl Drop for CachedPin {
    fn drop(&mut self) {
        for b in self.pin.iter_mut() {
            // Volatile, so the compiler keeps the wipe of a dying buffer.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        compiler_fence(Ordering::SeqCst);
    }
}

/// Keeps dmail's memory out of core dumps and away from unprivileged
/// ptrace once it holds a PIN.
pub fn protect_process() {
    // SAFETY: PR_SET_DUMPABLE takes an integer and changes no memory.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cached() -> CachedPin {
        CachedPin::new(b"1234", vec![0x98, 0x43, 0x10], 1)
    }

    #[test]
    fn replays_for_the_same_card_with_every_try_left() {
        assert_eq!(
            cached().may_replay(1, Some(&[0x98, 0x43, 0x10]), true, 3),
            Ok(())
        );
    }

    #[test]
    fn refuses_another_card_or_slot() {
        let c = cached();
        assert!(c.may_replay(1, Some(&[0x98, 0x43, 0x11]), true, 3).is_err());
        assert!(c.may_replay(2, Some(&[0x98, 0x43, 0x10]), true, 3).is_err());
        assert!(c.may_replay(1, None, true, 3).is_err());
        assert!(c.may_replay(1, Some(&[]), true, 3).is_err());
    }

    #[test]
    fn refuses_a_spent_try_or_a_sim_not_asking() {
        let c = cached();
        assert!(c.may_replay(1, Some(&[0x98, 0x43, 0x10]), true, 2).is_err());
        assert!(
            c.may_replay(1, Some(&[0x98, 0x43, 0x10]), false, 3)
                .is_err()
        );
    }
}
