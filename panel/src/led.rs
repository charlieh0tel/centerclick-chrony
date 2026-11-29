//! The system and NTP LEDs, through sysfs.

use std::fmt;
use std::fs;
use std::io;
use std::path::PathBuf;

use thiserror::Error;

use crate::rules::LedState;

/// The LEDs' sysfs directories, without the color-function suffix.
const LEDS: &str = "/sys/class/leds/ntp250:green";

/// A sysfs write that failed.
#[derive(Debug, Error)]
#[error("writing {value:?} to {path}")]
pub(crate) struct LedError {
    path: String,
    value: &'static str,
    #[source]
    error: io::Error,
}

/// The LEDs the panel drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LedName {
    System,
    Ntp,
}

impl fmt::Display for LedName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::System => "system",
            Self::Ntp => "ntp",
        })
    }
}

/// One LED and the state last written to it.
#[derive(Debug)]
pub(crate) struct Led {
    dir: PathBuf,
    /// The state last written; `None`: unknown (at start, after a flash).
    shown: Option<LedState>,
}

impl Led {
    pub(crate) fn with_name(name: LedName) -> Self {
        Self {
            dir: PathBuf::from(format!("{LEDS}:{name}")),
            shown: None,
        }
    }

    fn write(&self, file: &str, value: &'static str) -> Result<(), LedError> {
        let path = self.dir.join(file);
        fs::write(&path, value).map_err(|error| LedError {
            path: path.display().to_string(),
            value,
            error,
        })
    }

    /// Set the state unless already shown (writing `timer` again would
    /// restart the blink).
    pub(crate) fn set_state(&mut self, state: LedState) -> Result<(), LedError> {
        if self.shown == Some(state) {
            return Ok(());
        }
        match state {
            LedState::Off => {
                self.write("trigger", "none")?;
                self.write("brightness", "0")?;
            }
            LedState::On => {
                self.write("trigger", "none")?;
                self.write("brightness", "1")?;
            }
            LedState::Blink => self.write("trigger", "timer")?,
        }
        self.shown = Some(state);
        Ok(())
    }

    /// Flash step: trigger `none`, brightness 0; the state is then unknown.
    pub(crate) fn set_dark(&mut self) -> Result<(), LedError> {
        self.shown = None;
        self.write("trigger", "none")?;
        self.write("brightness", "0")
    }

    /// Flash step: brightness 1; the state is then unknown.
    pub(crate) fn set_lit(&mut self) -> Result<(), LedError> {
        self.shown = None;
        self.write("brightness", "1")
    }
}
