//! Button SW1: hold timing and the LED flash (NOTES.md "Front panel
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
/// Hold lengths, in samples, at which a flash starts.
const FLASH_AT: [u32; 13] = [5, 6, 13, 14, 15, 16, 23, 24, 25, 26, 27, 28, 35];
/// A release after more than this many samples powers off.
const POWEROFF_AFTER: u32 = 6;
/// ... reboots.
const REBOOT_AFTER: u32 = 16;
/// ... does nothing (stock factory reset and beyond).
const NOTHING_AFTER: u32 = 28;
/// A flash: this many steps of [`FLASH_STEP`], alternately dark and lit,
/// starting dark.
const FLASH_STEPS: u32 = 10;
const FLASH_STEP: Duration = Duration::from_millis(25);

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

/// An LED change a flash asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlashOutput {
    /// Both LEDs trigger `none`, brightness 0.
    Dark,
    /// Both LEDs brightness 1.
    Lit,
    /// The flash is over: both LEDs back to their states.
    Restore,
}

/// A flash in progress.
#[derive(Clone, Copy, Debug)]
struct Flash {
    started: Timestamp,
    /// The next step to output; [`FLASH_STEPS`]: the restore.
    next_step: u32,
}

impl Flash {
    fn step_time(&self, step: u32) -> Timestamp {
        self.started + FLASH_STEP * step
    }
}

/// The button's hold and flash state.
#[derive(Debug, Default)]
pub(crate) struct Button {
    /// When the current press began; `None`: released.
    pressed_at: Option<Timestamp>,
    /// Index in [`FLASH_AT`] of this press's next flash.
    next_flash: usize,
    /// The running flash; it runs to the end after a release.
    flash: Option<Flash>,
}

impl Button {
    /// The button went down at `at`; ignored while already down.
    pub(crate) fn press(&mut self, at: Timestamp) {
        if self.pressed_at.is_none() {
            self.pressed_at = Some(at);
            self.next_flash = 0;
        }
    }

    /// The button went up at `at`: the action, if any.  Ignored (`None`)
    /// while already up.
    pub(crate) fn release(&mut self, at: Timestamp) -> Option<HoldAction> {
        self.pressed_at
            .take()
            .and_then(|pressed| release_action(at.since(pressed)))
    }

    /// True while a flash runs.
    pub(crate) fn flashing(&self) -> bool {
        self.flash.is_some()
    }

    /// When the next flash starts, if the button is down.
    fn next_flash_time(&self) -> Option<Timestamp> {
        let pressed = self.pressed_at?;
        FLASH_AT.get(self.next_flash).map(|&n| pressed + SAMPLE * n)
    }

    /// When [`Button::tick`] next has work, if ever.
    pub(crate) fn deadline(&self) -> Option<Timestamp> {
        match self.flash {
            Some(flash) => Some(flash.step_time(flash.next_step)),
            None => self.next_flash_time(),
        }
    }

    /// Advance to `now`: the LED changes due, in order.  A late call
    /// skips to the latest step; flash starts due during a flash wait for
    /// its end, and several due at once start one flash.
    pub(crate) fn tick(&mut self, now: Timestamp) -> Vec<FlashOutput> {
        let ended = self.advance_flash(now);
        let started = if self.flash.is_none() && self.next_flash_time().is_some_and(|t| t <= now) {
            while self.next_flash_time().is_some_and(|t| t <= now) {
                self.next_flash += 1;
            }
            self.flash = Some(Flash {
                started: now,
                next_step: 1,
            });
            Some(FlashOutput::Dark)
        } else {
            None
        };
        ended.into_iter().chain(started).collect()
    }

    /// The running flash's output due by `now`, if any.
    fn advance_flash(&mut self, now: Timestamp) -> Option<FlashOutput> {
        let flash = self.flash?;
        if flash.step_time(flash.next_step) > now {
            return None;
        }
        let elapsed = now.since(flash.started);
        let due = u32::try_from(elapsed.as_nanos() / FLASH_STEP.as_nanos()).unwrap_or(u32::MAX);
        if due >= FLASH_STEPS {
            self.flash = None;
            return Some(FlashOutput::Restore);
        }
        self.flash = Some(Flash {
            next_step: due + 1,
            ..flash
        });
        Some(if due % 2 == 0 {
            FlashOutput::Dark
        } else {
            FlashOutput::Lit
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Button;
    use super::FlashOutput;
    use super::HoldAction;
    use super::Timestamp;
    use super::release_action;
    use std::time::Duration;

    const NS: Duration = Duration::from_nanos(1);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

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

    /// The times flashes start in one hold, ms after the press, ticking
    /// at every deadline.
    fn flash_starts(hold: Duration) -> Vec<u64> {
        let t0 = Timestamp::from(Duration::from_secs(100));
        let mut b = Button::default();
        b.press(t0);
        let mut starts = Vec::new();
        while let Some(d) = b.deadline() {
            if d.since(t0) >= hold {
                break;
            }
            let out = b.tick(d);
            if out.last() == Some(&FlashOutput::Dark) && b.flash.is_some_and(|f| f.next_step == 1) {
                starts.push(u64::try_from(d.since(t0).as_millis()).unwrap());
            }
        }
        starts
    }

    #[test]
    fn flash_windows() {
        assert_eq!(
            flash_starts(ms(20_000)),
            [
                2500, 3000, 6500, 7000, 7500, 8000, 11500, 12000, 12500, 13000, 13500, 14000, 17500
            ]
        );
        assert_eq!(flash_starts(ms(2500)), Vec::<u64>::new());
    }

    #[test]
    fn flash_pattern_then_restore() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        let start = t0 + ms(2500);
        assert_eq!(b.deadline(), Some(start));
        assert_eq!(b.tick(t0 + ms(2499)), Vec::new());
        let mut outputs = Vec::new();
        while let Some(d) = b.deadline() {
            if d >= t0 + ms(3000) {
                break;
            }
            assert_eq!(d.since(start).as_millis() % 25, 0);
            outputs.extend(b.tick(d));
        }
        let mut expected = [FlashOutput::Dark, FlashOutput::Lit].repeat(5);
        expected.push(FlashOutput::Restore);
        assert_eq!(outputs, expected);
        assert_eq!(b.deadline(), Some(t0 + ms(3000)));
    }

    #[test]
    fn release_mid_flash_finishes_flash() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(3000)), [FlashOutput::Dark]);
        assert_eq!(b.release(t0 + ms(3100)), Some(HoldAction::Poweroff));
        assert_eq!(b.tick(t0 + ms(3250)), [FlashOutput::Restore]);
        assert_eq!(b.deadline(), None);
    }

    #[test]
    fn late_tick_skips_steps_and_coalesces_starts() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        // 2.5 s and 3.0 s both due: one flash, next at 6.5 s.
        assert_eq!(b.tick(t0 + ms(3010)), [FlashOutput::Dark]);
        // 60 ms in: step 2 (dark).
        assert_eq!(b.tick(t0 + ms(3070)), [FlashOutput::Dark]);
        assert_eq!(b.tick(t0 + ms(3095)), [FlashOutput::Lit]);
        // Far past the end.
        assert_eq!(b.tick(t0 + ms(5000)), [FlashOutput::Restore]);
        assert_eq!(b.deadline(), Some(t0 + ms(6500)));
    }

    #[test]
    fn start_waits_for_running_flash() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(2900)), [FlashOutput::Dark]);
        // 3.0 s due while flashing: starts with the restore at 3.15 s.
        assert_eq!(b.deadline(), Some(t0 + ms(2925)));
        assert_eq!(
            b.tick(t0 + ms(3150)),
            [FlashOutput::Restore, FlashOutput::Dark]
        );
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
        assert_eq!(b.deadline(), None);
    }

    #[test]
    fn new_press_restarts_windows() {
        let t0 = Timestamp::from(Duration::from_secs(1));
        let mut b = Button::default();
        b.press(t0);
        assert_eq!(b.tick(t0 + ms(2500)), [FlashOutput::Dark]);
        assert_eq!(b.tick(t0 + ms(2750)), [FlashOutput::Restore]);
        assert_eq!(b.release(t0 + ms(2800)), None);
        let t1 = t0 + ms(5000);
        b.press(t1);
        assert_eq!(b.deadline(), Some(t1 + ms(2500)));
    }
}
