//! NTP250 front panel: the system and NTP LEDs and button SW1, with the
//! rules of NOTES.md "Front panel rules".  One thread, one poll(2) loop
//! over GPIO edge events, rtnetlink notifications and two timerfds: the
//! 5 s status period, and the button's hold and flash timing (armed only
//! while there is one).

mod button;
mod chrony;
mod inputs;
mod led;
mod net;
mod rules;

use std::collections::HashMap;
use std::error::Error;
use std::os::fd::AsFd;
use std::os::fd::OwnedFd;
use std::process::Command;
use std::process::ExitCode;
use std::time::Duration;

use gpiocdev::Request;
use gpiocdev::line::EdgeKind;
use nix::errno::Errno;
use nix::poll::PollFd;
use nix::poll::PollFlags;
use nix::poll::PollTimeout;
use nix::poll::poll;
use nix::sys::time::TimeSpec;
use nix::sys::timerfd::ClockId;
use nix::sys::timerfd::Expiration;
use nix::sys::timerfd::TimerFd;
use nix::sys::timerfd::TimerFlags;
use nix::sys::timerfd::TimerSetTimeFlags;
use nix::time::ClockId as TimeClockId;
use nix::time::clock_gettime;
use thiserror::Error;

use crate::button::Button;
use crate::button::FlashOutput;
use crate::button::HoldAction;
use crate::button::Timestamp;
use crate::inputs::GpioError;
use crate::inputs::Line;
use crate::led::Led;
use crate::led::LedError;
use crate::led::LedName;
use crate::net::NetError;
use crate::rules::LedState;
use crate::rules::SystemInputs;

/// The status period: chrony, temperature, DC.
const STATUS_PERIOD: Duration = Duration::from_secs(5);

/// A failure that stops the panel (systemd restarts it).
#[derive(Debug, Error)]
enum PanelError {
    #[error(transparent)]
    Led(#[from] LedError),
    #[error(transparent)]
    Gpio(#[from] GpioError),
    #[error(transparent)]
    Net(#[from] NetError),
    #[error("{what}")]
    System {
        what: &'static str,
        #[source]
        error: Errno,
    },
}

/// A `nix` call's error as a [`PanelError`].
fn system(what: &'static str) -> impl FnOnce(Errno) -> PanelError {
    move |error| PanelError::System { what, error }
}

/// An error and its causes, one line.
fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(e) = cause {
        text.push_str(": ");
        text.push_str(&e.to_string());
        cause = e.source();
    }
    text
}

/// The last error logged per input, so a lasting failure logs once.
#[derive(Debug, Default)]
struct Warnings(HashMap<&'static str, String>);

impl Warnings {
    /// The value, or `None` with the error logged to stderr if it differs
    /// from the last for this input.
    fn check<T, E: Error>(&mut self, input: &'static str, result: Result<T, E>) -> Option<T> {
        match result {
            Ok(value) => {
                if self.0.remove(input).is_some() {
                    eprintln!("{input}: ok");
                }
                Some(value)
            }
            Err(e) => {
                let text = chain(&e);
                if self.0.get(input) != Some(&text) {
                    eprintln!("{input}: {text}");
                    self.0.insert(input, text);
                }
                None
            }
        }
    }
}

fn now() -> Result<Timestamp, PanelError> {
    clock_gettime(TimeClockId::CLOCK_MONOTONIC)
        .map(|t| Timestamp::from(Duration::from(t)))
        .map_err(system("clock_gettime"))
}

/// The panel's devices and state.
struct Panel {
    system: Led,
    ntp: Led,
    /// The states the rules ask for; shown except during a flash.
    system_wanted: LedState,
    ntp_wanted: LedState,
    button: Button,
    button_line: Request,
    poe_line: Request,
    barrel_line: Request,
    /// rtnetlink link and address notifications.
    netlink: OwnedFd,
    /// The last network test.
    network: bool,
    status_timer: TimerFd,
    button_timer: TimerFd,
    warnings: Warnings,
}

impl Panel {
    fn with_devices() -> Result<Self, PanelError> {
        let timer = || {
            TimerFd::new(
                ClockId::CLOCK_MONOTONIC,
                TimerFlags::TFD_NONBLOCK | TimerFlags::TFD_CLOEXEC,
            )
            .map_err(system("timerfd_create"))
        };
        Ok(Self {
            system: Led::with_name(LedName::System),
            ntp: Led::with_name(LedName::Ntp),
            system_wanted: LedState::Blink,
            ntp_wanted: LedState::Off,
            button: Button::default(),
            button_line: inputs::request(Line::ButtonFront)?,
            poe_line: inputs::request(Line::PoeSense)?,
            barrel_line: inputs::request(Line::BarrelMech)?,
            netlink: net::subscribe()?,
            network: false,
            status_timer: timer()?,
            button_timer: timer()?,
            warnings: Warnings::default(),
        })
    }

    fn flashing(&self) -> bool {
        self.button.flashing()
    }

    fn set_wanted(&mut self, name: LedName, state: LedState) -> Result<(), LedError> {
        match name {
            LedName::System => self.system_wanted = state,
            LedName::Ntp => self.ntp_wanted = state,
        }
        if self.flashing() {
            return Ok(());
        }
        match name {
            LedName::System => self.system.set_state(state),
            LedName::Ntp => self.ntp.set_state(state),
        }
    }

    fn update_ntp(&mut self) -> Result<(), LedError> {
        let tracking = self.warnings.check("chrony tracking", chrony::tracking());
        let warnings = &mut self.warnings;
        let state = rules::ntp_led(tracking.as_ref(), || {
            warnings
                .check("chrony sourcestats", chrony::pps_jitter())
                .flatten()
        });
        self.set_wanted(LedName::Ntp, state)
    }

    fn update_network(&mut self) {
        self.network = self.warnings.check("network", net::read()).unwrap_or(false);
    }

    fn update_system(&mut self) -> Result<(), LedError> {
        let barrel = inputs::active(&self.barrel_line, Line::BarrelMech);
        let poe = inputs::active(&self.poe_line, Line::PoeSense);
        let inputs = SystemInputs {
            temperature: self.warnings.check("temperature", inputs::temperature()),
            barrel: self.warnings.check("barrel-mech", barrel).unwrap_or(false),
            dc: self.warnings.check("DC", inputs::dc()),
            poe: self.warnings.check("poe-sense", poe).unwrap_or(false),
            network: self.network,
        };
        match rules::system_led(&inputs) {
            Some(state) => self.set_wanted(LedName::System, state),
            None => Ok(()),
        }
    }

    fn apply_flash(&mut self, output: FlashOutput) -> Result<(), LedError> {
        match output {
            FlashOutput::Dark => {
                self.system.set_dark()?;
                self.ntp.set_dark()
            }
            FlashOutput::Lit => {
                self.system.set_lit()?;
                self.ntp.set_lit()
            }
            FlashOutput::Restore => {
                self.system.set_state(self.system_wanted)?;
                self.ntp.set_state(self.ntp_wanted)
            }
        }
    }

    /// Act on the button's queued edges.
    fn read_button(&mut self) -> Result<(), PanelError> {
        let error = |error| GpioError::Line {
            line: Line::ButtonFront,
            error,
        };
        while self.button_line.has_edge_event().map_err(error)? {
            let event = self.button_line.read_edge_event().map_err(error)?;
            let at = Timestamp::from(Duration::from_nanos(event.timestamp_ns));
            match event.kind {
                EdgeKind::Rising => self.button.press(at),
                EdgeKind::Falling => {
                    if let Some(action) = self.button.release(at) {
                        run(action);
                    }
                }
            }
        }
        Ok(())
    }

    /// Advance the button to now and arm its timer for the next deadline.
    fn tick_button(&mut self) -> Result<(), PanelError> {
        let now = now()?;
        for output in self.button.tick(now) {
            self.apply_flash(output)?;
        }
        match self.button.deadline() {
            Some(at) => self.button_timer.set(
                Expiration::OneShot(TimeSpec::from_duration(Duration::from(at))),
                TimerSetTimeFlags::TFD_TIMER_ABSTIME,
            ),
            None => self.button_timer.unset(),
        }
        .map_err(system("timerfd_settime"))
    }

    fn run(mut self) -> Result<(), PanelError> {
        self.system.set_state(self.system_wanted)?;
        self.ntp.set_state(self.ntp_wanted)?;
        if inputs::active(&self.button_line, Line::ButtonFront)? {
            self.button.press(now()?);
        }
        self.update_network();
        self.update_ntp()?;
        self.update_system()?;
        self.status_timer
            .set(
                Expiration::Interval(TimeSpec::from_duration(STATUS_PERIOD)),
                TimerSetTimeFlags::empty(),
            )
            .map_err(system("timerfd_settime"))?;
        self.tick_button()?;
        loop {
            let ready = self.wait()?;
            if ready.button {
                self.read_button()?;
            }
            if ready.poe {
                discard_events(&self.poe_line, Line::PoeSense)?;
            }
            if ready.barrel {
                discard_events(&self.barrel_line, Line::BarrelMech)?;
            }
            if ready.netlink {
                net::drain(&self.netlink)?;
                self.update_network();
            }
            let status_due = ready.status && expired(&self.status_timer)?;
            if status_due {
                self.update_ntp()?;
            }
            if status_due || ready.poe || ready.barrel || ready.netlink {
                self.update_system()?;
            }
            if ready.button_timer {
                expired(&self.button_timer)?;
            }
            self.tick_button()?;
        }
    }

    /// Block until an input is ready.
    fn wait(&self) -> Result<Ready, PanelError> {
        let mut fds = [
            PollFd::new(self.button_line.as_fd(), PollFlags::POLLIN),
            PollFd::new(self.poe_line.as_fd(), PollFlags::POLLIN),
            PollFd::new(self.barrel_line.as_fd(), PollFlags::POLLIN),
            PollFd::new(self.netlink.as_fd(), PollFlags::POLLIN),
            PollFd::new(self.status_timer.as_fd(), PollFlags::POLLIN),
            PollFd::new(self.button_timer.as_fd(), PollFlags::POLLIN),
        ];
        loop {
            match poll(&mut fds, PollTimeout::NONE) {
                Ok(_) => break,
                Err(Errno::EINTR) => {}
                Err(e) => return Err(system("poll")(e)),
            }
        }
        let ready = |fd: &PollFd<'_>| fd.any().unwrap_or(false);
        Ok(Ready {
            button: ready(&fds[0]),
            poe: ready(&fds[1]),
            barrel: ready(&fds[2]),
            netlink: ready(&fds[3]),
            status: ready(&fds[4]),
            button_timer: ready(&fds[5]),
        })
    }
}

/// Which of the loop's inputs poll(2) found ready.
#[derive(Clone, Copy, Debug)]
struct Ready {
    button: bool,
    poe: bool,
    barrel: bool,
    netlink: bool,
    status: bool,
    button_timer: bool,
}

/// Consume a timerfd's expirations: true if there were any (none if it
/// was re-armed since poll(2)).
fn expired(timer: &TimerFd) -> Result<bool, PanelError> {
    match timer.wait() {
        Ok(()) => Ok(true),
        Err(Errno::EAGAIN) => Ok(false),
        Err(e) => Err(system("timerfd read")(e)),
    }
}

/// Consume a line's queued edges; the value is read when needed.
fn discard_events(request: &Request, line: Line) -> Result<(), GpioError> {
    let error = |error| GpioError::Line { line, error };
    while request.has_edge_event().map_err(error)? {
        request.read_edge_event().map_err(error)?;
    }
    Ok(())
}

/// `systemctl ACTION`; a failure is logged.
fn run(action: HoldAction) {
    eprintln!("button: {action}");
    match Command::new("systemctl").arg(action.to_string()).status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("systemctl {action}: {status}"),
        Err(e) => eprintln!("systemctl {action}: {e}"),
    }
}

fn main() -> ExitCode {
    match Panel::with_devices().and_then(Panel::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ntp250-panel: {}", chain(&e));
            ExitCode::FAILURE
        }
    }
}
