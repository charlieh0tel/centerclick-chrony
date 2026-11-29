//! GPIO lines and sysfs readings.

use std::fmt;
use std::fs;
use std::io;
use std::num::ParseIntError;
use std::time::Duration;

use gpiocdev::Request;
use gpiocdev::line::Bias;
use gpiocdev::line::EdgeDetection;
use gpiocdev::line::Value;
use thiserror::Error;

use crate::rules::AdcCount;
use crate::rules::MilliCelsius;

/// The consumer name on the panel's GPIO lines.
const CONSUMER: &str = "ntp250-panel";
/// The button's debounce period, applied by the kernel.
const BUTTON_DEBOUNCE: Duration = Duration::from_millis(10);
/// SoC temperature, millidegrees C.
const TEMPERATURE: &str = "/sys/class/thermal/thermal_zone0/temp";
/// SARADC channel 0: DC input through the divider.
const ADC: &str = "/sys/bus/iio/devices/iio:device0/in_voltage0_raw";

/// A GPIO line by name (`gpio-line-names`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Line {
    /// SW1, 1 while pressed; pulled down.
    ButtonFront,
    /// 1 while PoE powers the unit.
    PoeSense,
    /// 1 while a DC plug is in.
    BarrelMech,
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ButtonFront => "button-front",
            Self::PoeSense => "poe-sense",
            Self::BarrelMech => "barrel-mech",
        })
    }
}

/// A GPIO failure.
#[derive(Debug, Error)]
pub(crate) enum GpioError {
    #[error("no GPIO line {0}")]
    NotFound(Line),
    #[error("GPIO line {line}")]
    Line {
        line: Line,
        #[source]
        error: gpiocdev::Error,
    },
}

/// A sysfs reading that failed.
#[derive(Debug, Error)]
pub(crate) enum ReadError {
    #[error("reading {path}")]
    Io {
        path: &'static str,
        #[source]
        error: io::Error,
    },
    #[error("parsing {path}")]
    Parse {
        path: &'static str,
        #[source]
        error: ParseIntError,
    },
}

/// Request a line as an input with events on both edges (kernel
/// timestamps, CLOCK_MONOTONIC); bias as is and no debounce, except the
/// button: pull-down and [`BUTTON_DEBOUNCE`].
pub(crate) fn request(line: Line) -> Result<Request, GpioError> {
    let found = gpiocdev::find_named_line(&line.to_string()).ok_or(GpioError::NotFound(line))?;
    let mut builder = Request::builder();
    builder
        .with_consumer(CONSUMER)
        .with_found_line(&found)
        .as_input()
        .with_edge_detection(EdgeDetection::BothEdges);
    match line {
        Line::ButtonFront => {
            builder
                .with_bias(Bias::PullDown)
                .with_debounce_period(BUTTON_DEBOUNCE);
        }
        Line::PoeSense | Line::BarrelMech => {}
    }
    builder
        .request()
        .map_err(|error| GpioError::Line { line, error })
}

/// True if the line is 1.
pub(crate) fn active(request: &Request, line: Line) -> Result<bool, GpioError> {
    request
        .lone_value()
        .map(|v| v == Value::Active)
        .map_err(|error| GpioError::Line { line, error })
}

/// An integer sysfs attribute.
fn read_integer(path: &'static str) -> Result<i64, ReadError> {
    fs::read_to_string(path)
        .map_err(|error| ReadError::Io { path, error })?
        .trim()
        .parse()
        .map_err(|error| ReadError::Parse { path, error })
}

pub(crate) fn temperature() -> Result<MilliCelsius, ReadError> {
    read_integer(TEMPERATURE).map(MilliCelsius::from)
}

pub(crate) fn dc() -> Result<AdcCount, ReadError> {
    read_integer(ADC).map(AdcCount::from)
}
