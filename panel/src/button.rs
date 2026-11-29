//! Button SW1: hold timing and the LED hold feedback (NOTES.md "Front panel
//! rules"), free of I/O.  The script counted 0.5 s samples; a hold of n
//! samples is a hold of n x 0.5 s here.

use std::fmt;
use std::ops::Add;
use std::time::Duration;

/// A CLOCK_MONOTONIC time, the clock of GPIO edge events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Timestamp(Duration);

impl From<Duration> for Timestamp {
    fn from(value: Duration) -> Self {
        Self(value)
    }
}

impl From<Timestamp> for Duration {
    fn from(value: Timestamp) -> Self {
        value.0
    }
}

impl Add<Duration> for Timestamp {
    type Output = Self;

    fn add(self, rhs: Duration) -> Self {
        Self(self.0 + rhs)
    }
}

impl Timestamp {
    /// The time from `earlier` to this, 0 if `earlier` is later.
    fn since(self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

/// The script's button sample period, the unit of the hold rules.
const SAMPLE: Duration = Duration::from_millis(500);
/// A release after more than this many samples powers off.
const POWEROFF_AFTER: u32 = 6;
/// ... reboots.
const REBOOT_AFTER: u32 = 16;
/// ... does nothing (stock factory reset and beyond).
const NOTHING_AFTER: u32 = 28;
/// Half period of the poweroff window's blink: 4 Hz.
const POWEROFF_BLINK: Duration = Duration::from_millis(125);
/// Half period of the reboot window's alternation: 8 Hz.
const REBOOT_BLINK: Duration = Duration::from_micros(62_500);
/// The smallest time step, to land just inside an exclusive bound.
const TICK: Duration = Duration::from_nanos(1);

/// What a release does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HoldAction {
    Poweroff,
    Reboot,
}

impl fmt::Display for HoldAction {
    /// The `systemctl` verb.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Poweroff => "poweroff",
            Self::Reboot => "reboot",
        })
    }
}

/// The action of a release after a hold of `held`.
pub(crate) fn release_action(held: Duration) -> Option<HoldAction> {
    if held > SAMPLE * NOTHING_AFTER {
        None
    } else if held > SAMPLE * REBOOT_AFTER {
        Some(HoldAction::Reboot)
    } else if held > SAMPLE * POWEROFF_AFTER {
        Some(HoldAction::Poweroff)
    } else {
        None
    }
}

/// Which of the system and NTP LEDs are lit in a feedback step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lit {
    pub(crate) system: bool,
    pub(crate) ntp: bool,
}

/// An LED change the hold feedback asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feedback {
    /// Both LEDs trigger `none`, lit as given.
    Show(Lit),
    /// The feedback is over: both LEDs back to their states.
    Restore,
}

/// The number of whole half periods `half` in `elapsed`.
fn phase(elapsed: Duration, half: Duration) -> u128 {
    elapsed.as_nanos() / half.as_nanos()
}

/// The feedback while held for `held`: in the poweroff window both LEDs
/// blink together at 4 Hz, starting dark; in the reboot window they
/// alternate at 8 Hz, starting with the system LED; otherwise none.
fn feedback(held: Duration) -> Option<Lit> {
    match release_action(held)? {
        HoldAction::Poweroff => {
            let lit = !phase(held - SAMPLE * POWEROFF_AFTER, POWEROFF_BLINK).is_multiple_of(2);
            Some(Lit {
                system: lit,
                ntp: lit,
            })
        }
        HoldAction::Reboot => {
            let system = phase(held - SAMPLE * REBOOT_AFTER, REBOOT_BLINK).is_multiple_of(2);
            Some(Lit {
                system,
                ntp: !system,
            })
        }
    }
}

/// The next hold length after `held` at which [`feedback`] can change.
fn next_change(held: Duration) -> Option<Duration> {
    let poweroff = SAMPLE * POWEROFF_AFTER;
    let reboot = SAMPLE * REBOOT_AFTER;
    let nothing = SAMPLE * NOTHING_AFTER;
    if held <= poweroff {
        return Some(poweroff + TICK);
    }
    if held > nothing {
        return None;
    }
    let (start, end, half) = if held <= reboot {
        (poweroff, reboot, POWEROFF_BLINK)
    } else {
        (reboot, nothing, REBOOT_BLINK)
    };
    let steps = u32::try_from(phase(held - start, half) + 1).unwrap_or(u32::MAX);
    let next = start.saturating_add(half.saturating_mul(steps));
    Some(if next > end { end + TICK } else { next })
}

/// The button's hold and feedback state.
#[derive(Debug, Default)]
pub(crate) struct Button {
    /// When the current press began; `None`: released.
    pressed_at: Option<Timestamp>,
    /// The feedback step shown; `None`: the LEDs show their states.
    shown: Option<Lit>,
}

impl Button {
    /// The button went down at `at`; ignored while already down.
    pub(crate) fn press(&mut self, at: Timestamp) {
        if self.pressed_at.is_none() {
            self.pressed_at = Some(at);
        }
    }

    /// The button went up at `at`: the action, if any.  Ignored (`None`)
    /// while already up.  The next [`Button::tick`] restores the LEDs.
    pub(crate) fn release(&mut self, at: Timestamp) -> Option<HoldAction> {
        self.pressed_at
            .take()
            .and_then(|pressed| release_action(at.since(pressed)))
    }

    /// True while feedback is shown in place of the LED states.
    pub(crate) fn showing(&self) -> bool {
        self.shown.is_some()
    }

    /// When [`Button::tick`] next has work after a tick at `now`, if ever.
    pub(crate) fn deadline(&self, now: Timestamp) -> Option<Timestamp> {
        let pressed = self.pressed_at?;
        next_change(now.since(pressed)).map(|held| pressed + held)
    }

    /// Advance to `now`: the LED change due, if any.
    pub(crate) fn tick(&mut self, now: Timestamp) -> Option<Feedback> {
        let wanted = self
            .pressed_at
            .and_then(|pressed| feedback(now.since(pressed)));
        if wanted == self.shown {
            return None;
        }
        self.shown = wanted;
        Some(wanted.map_or(Feedback::Restore, Feedback::Show))
    }
}

#[cfg(test)]
mod tests {
    use super::Button;
    use super::Feedback;
    use super::HoldAction;
    use super::Lit;
    use super::Timestamp;
    use super::release_action;
    use std::time::Duration;

    const NS: Duration = Duration::from_nanos(1);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    const DARK: Lit = Lit {
        system: false,
        ntp: false,
    };
    const BOTH: Lit = Lit {
        system: true,
        ntp: true,
    };
    const SYSTEM: Lit = Lit {
        system: true,
        ntp: false,
    };
    const NTP: Lit = Lit {
        system: false,
        ntp: true,
    };

    #[test]
    fn hold_windows() {
        assert_eq!(release_action(Duration::ZERO), None);
        assert_eq!(release_action(ms(3000)), None);
        assert_eq!(release_action(ms(3000) + NS), Some(HoldAction::Poweroff));
        assert_eq!(release_action(ms(8000)), Some(HoldAction::Poweroff));
        assert_eq!(release_action(ms(8000) + NS), Some(HoldAction::Reboot));
        assert_eq!(release_action(ms(14000)), Some(HoldAction::Reboot));
        assert_eq!(release_action(ms(14000) + NS), None);
        assert_eq!(release_action(ms(60_000)), None);
    }

    #[test]
    fn action_names() {
        assert_eq!(HoldAction::Poweroff.to_string(), "poweroff");
        assert_eq!(HoldAction::Reboot.to_string(), "reboot");
    }

    /// Every change in one hold, as (ms after the press, feedback),
    /// ticking at every deadline, then the release.
    fn changes(hold: Duration) -> Vec<(u64, Feedback)> {
        let t0 = Timestamp::from(Duration::from_secs(100));
        let mut b = Button::default();
        b.press(t0);
        let mut out = Vec::new();
        let mut now = t0;
        while let Some(d) = b.deadline(now) {
            if d.since(t0) > hold {
                break;
            }
            now = d;
            if let Some(f) = b.tick(now) {
                out.push((u64::try_from(now.since(t0).as_millis()).unwrap(), f));
            }
        }
        b.release(t0 + hold);
        if let Some(f) = b.tick(t0 + hold) {
            out.push((u64::try_from(hold.as_millis()).unwrap(), f));
        }
        out
    }

    #[test]
    fn nothing_before_poweroff_window() {
        assert_eq!(changes(ms(3000)), []);
    }

    #[test]
    fn poweroff_window_blinks_together_at_4hz() {
        let c = changes(ms(3600));
        assert_eq!(
            c,
            [
                (3000, Feedback::Show(DARK)),
                (3125, Feedback::Show(BOTH)),
                (3250, Feedback::Show(DARK)),
                (3375, Feedback::Show(BOTH)),
                (3500, Feedback::Show(DARK)),
                (3600, Feedback::Restore),
            ]
        );
    }

    #[test]
    fn reboot_window_alternates_at_8hz() {
        let c = changes(ms(8200));
        let tail: Vec<_> = c.iter().filter(|(t, _)| *t >= 7875).copied().collect();
        assert_eq!(
            tail,
            [
                (7875, Feedback::Show(BOTH)),
                // 8.0 s is still poweroff (phase 40, dark); reboot from
                // 1 ns later.
                (8000, Feedback::Show(DARK)),
                (8000, Feedback::Show(SYSTEM)),
                (8062, Feedback::Show(NTP)),
                (8125, Feedback::Show(SYSTEM)),
                (8187, Feedback::Show(NTP)),
                (8200, Feedback::Restore),
            ]
        );
    }

    #[test]
    fn feedback_ends_after_reboot_window() {
        let c = changes(ms(20_000));
        let last = c.last().copied().unwrap();
        assert_eq!(last, (14000, Feedback::Restore));
        // 3.0-8.0 s: 40 half periods + 1; 8.0-14.0 s: 96 + 1; restore.
        assert_eq!(c.len(), 41 + 97 + 1);
    }

    #[test]
    fn boundaries_match_release_action() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(3000)), None);
        assert_eq!(b.deadline(t0 + ms(3000)), Some(t0 + ms(3000) + NS));
        assert_eq!(b.tick(t0 + ms(3000) + NS), Some(Feedback::Show(DARK)));
        // 8.0 s is still the poweroff window (dark, phase 40).
        assert_eq!(b.deadline(t0 + ms(7875)), Some(t0 + ms(8000)));
        assert_eq!(b.deadline(t0 + ms(8000)), Some(t0 + ms(8000) + NS));
        assert_eq!(
            b.deadline(t0 + ms(8000) + NS),
            Some(t0 + ms(8000) + ms(62) + Duration::from_micros(500))
        );
        assert_eq!(b.deadline(t0 + ms(13_950)), Some(t0 + ms(14_000)));
        assert_eq!(b.deadline(t0 + ms(14_000)), Some(t0 + ms(14_000) + NS));
        assert_eq!(b.deadline(t0 + ms(14_000) + NS), None);
    }

    #[test]
    fn late_tick_shows_current_step() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(3130)), Some(Feedback::Show(BOTH)));
        assert_eq!(b.deadline(t0 + ms(3130)), Some(t0 + ms(3250)));
        assert_eq!(b.tick(t0 + ms(9000)), Some(Feedback::Show(SYSTEM)));
        assert!(b.showing());
    }

    #[test]
    fn release_restores() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(3200)), Some(Feedback::Show(BOTH)));
        assert_eq!(b.release(t0 + ms(3300)), Some(HoldAction::Poweroff));
        assert_eq!(b.deadline(t0 + ms(3300)), None);
        assert_eq!(b.tick(t0 + ms(3300)), Some(Feedback::Restore));
        assert!(!b.showing());
        assert_eq!(b.tick(t0 + ms(3400)), None);
    }

    #[test]
    fn repeated_edges_ignored() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        assert_eq!(b.release(t0), None);
        b.press(t0);
        b.press(t0 + ms(2000));
        assert_eq!(b.release(t0 + ms(3500)), Some(HoldAction::Poweroff));
        assert_eq!(b.release(t0 + ms(9000)), None);
        assert_eq!(b.deadline(t0 + ms(9000)), None);
    }

    #[test]
    fn new_press_restarts_windows() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.release(t0 + ms(2800)), None);
        let t1 = t0 + ms(5000);
        b.press(t1);
        assert_eq!(b.deadline(t1), Some(t1 + ms(3000) + NS));
    }
}
