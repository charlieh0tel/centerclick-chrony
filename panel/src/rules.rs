//! The status rules of NOTES.md "Front panel rules", free of I/O.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use thiserror::Error;

/// An LED's state, as the panel sets it through sysfs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LedState {
    /// Trigger `none`, brightness 0.
    Off,
    /// Trigger `none`, brightness 1.
    On,
    /// Trigger `timer`.
    Blink,
}

impl fmt::Display for LedState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Blink => "blink",
        })
    }
}

/// A name that is not an [`LedState`].
#[derive(Debug, Error)]
#[error("unknown LED state {0:?}")]
pub(crate) struct ParseLedStateError(String);

impl FromStr for LedState {
    type Err = ParseLedStateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "off" => Ok(Self::Off),
            "on" => Ok(Self::On),
            "blink" => Ok(Self::Blink),
            _ => Err(ParseLedStateError(s.to_owned())),
        }
    }
}

/// A temperature, millidegrees C (`thermal_zone0/temp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MilliCelsius(i64);

impl From<i64> for MilliCelsius {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<MilliCelsius> for i64 {
    fn from(value: MilliCelsius) -> Self {
        value.0
    }
}

/// A raw SARADC reading (`in_voltage0_raw`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdcCount(i64);

impl From<i64> for AdcCount {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<AdcCount> for i64 {
    fn from(value: AdcCount) -> Self {
        value.0
    }
}

/// A voltage, mV.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Millivolts(i64);

impl From<i64> for Millivolts {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<Millivolts> for i64 {
    fn from(value: Millivolts) -> Self {
        value.0
    }
}

/// A time interval, ns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Nanoseconds(i64);

impl From<i64> for Nanoseconds {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<Nanoseconds> for i64 {
    fn from(value: Nanoseconds) -> Self {
        value.0
    }
}

/// SoC temperature limit: 135 F.
const TEMP_MAX: MilliCelsius = MilliCelsius(57222);
/// DC good range, inclusive.
const DC_MIN: Millivolts = Millivolts(7000);
const DC_MAX: Millivolts = Millivolts(14000);
/// DC below this reads as 0.
const DC_FLOOR: Millivolts = Millivolts(3000);
/// ADC scale: 62k/8.2k divider, 1.8 V full scale, 10 bit.
const ADC_MICROVOLTS_PER_COUNT: i64 = 15067;
const MICROVOLTS_PER_MILLIVOLT: i64 = 1000;
/// PPS std dev limit: 0.1 ms.
const JITTER_MAX: Nanoseconds = Nanoseconds(100_000);
/// A non-PPS reference below this stratum blinks the NTP LED.
const STRATUM_BLINK_BELOW: u16 = 8;
/// chrony leap status `Not synchronised`.
const LEAP_UNSYNCHRONIZED: u16 = 3;
/// chrony's reference name for the PPS refclock (`refid PPS`).
pub(crate) const PPS_REFERENCE: &str = "PPS";
/// The first group of the IPv6 addresses that do not count (`fe80:`).
const LINK_LOCAL_GROUP: u16 = 0xfe80;
const NANOSECONDS_PER_SECOND: f64 = 1e9;

impl AdcCount {
    /// The DC input voltage, integer arithmetic as the script; below
    /// [`DC_FLOOR`] it is 0.
    pub(crate) fn millivolts(self) -> Millivolts {
        let mv =
            Millivolts(self.0.wrapping_mul(ADC_MICROVOLTS_PER_COUNT) / MICROVOLTS_PER_MILLIVOLT);
        if mv < DC_FLOOR { Millivolts(0) } else { mv }
    }
}

impl Nanoseconds {
    /// From seconds, truncated toward zero (awk `printf "%d"`).
    pub(crate) fn from_seconds(seconds: f64) -> Self {
        // `as` truncates toward zero and saturates out of range.
        Self((seconds * NANOSECONDS_PER_SECOND) as i64)
    }
}

/// The inputs of the system LED, read each round.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SystemInputs {
    /// SoC temperature; `None`: unreadable.
    pub(crate) temperature: Option<MilliCelsius>,
    /// `barrel-mech` is 1 (DC plug in).
    pub(crate) barrel: bool,
    /// DC ADC; `None`: unreadable.
    pub(crate) dc: Option<AdcCount>,
    /// `poe-sense` is 1.
    pub(crate) poe: bool,
    /// The network test of [`network_good`].
    pub(crate) network: bool,
}

/// The system LED's state; `None`: leave it unchanged (DC plug in and
/// the ADC unreadable).
pub(crate) fn system_led(inputs: &SystemInputs) -> Option<LedState> {
    if !inputs.temperature.is_some_and(|t| t < TEMP_MAX) {
        return Some(LedState::Blink);
    }
    // DC: None not counted (plug out), else whether it is in range.
    let dc_good = if inputs.barrel {
        Some((DC_MIN..=DC_MAX).contains(&inputs.dc?.millivolts()))
    } else {
        None
    };
    let good = dc_good == Some(true) || inputs.poe;
    let bad = dc_good == Some(false);
    Some(if good && !bad && inputs.network {
        LedState::On
    } else {
        LedState::Blink
    })
}

/// What chrony's `tracking` gives the NTP rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrackingSummary {
    /// chrony leap status: 0 normal, 1 insert, 2 delete, 3 unsynchronized.
    pub(crate) leap_status: u16,
    /// The reference name, as `chronyc -n` prints it.
    pub(crate) reference: String,
    pub(crate) stratum: u16,
}

/// The NTP LED's state.  `tracking`: `None` if the query failed.
/// `pps_jitter` is called only when the reference is PPS; it gives
/// `None` when there is no PPS row or the query failed.
pub(crate) fn ntp_led(
    tracking: Option<&TrackingSummary>,
    pps_jitter: impl FnOnce() -> Option<Nanoseconds>,
) -> LedState {
    let Some(tracking) = tracking else {
        return LedState::Off;
    };
    if tracking.leap_status == LEAP_UNSYNCHRONIZED {
        LedState::Off
    } else if tracking.reference != PPS_REFERENCE {
        if tracking.stratum < STRATUM_BLINK_BELOW {
            LedState::Blink
        } else {
            LedState::Off
        }
    } else if pps_jitter().unwrap_or(JITTER_MAX) > JITTER_MAX {
        LedState::Blink
    } else {
        LedState::On
    }
}

/// True if the address counts for the network test: IPv4 outside
/// 169.254/16 (self-assigned when DHCP fails), or IPv6 whose first group
/// is not `fe80`.
pub(crate) fn address_counts(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => !a.is_link_local(),
        IpAddr::V6(a) => a.segments()[0] != LINK_LOCAL_GROUP,
    }
}

/// The network test: link `LOWER_UP` and an address that counts.
pub(crate) fn network_good(lower_up: bool, addresses: &[IpAddr]) -> bool {
    lower_up && addresses.iter().copied().any(address_counts)
}

#[cfg(test)]
mod tests {
    use super::AdcCount;
    use super::LedState;
    use super::MilliCelsius;
    use super::Millivolts;
    use super::Nanoseconds;
    use super::SystemInputs;
    use super::TrackingSummary;
    use super::network_good;
    use super::ntp_led;
    use super::system_led;
    use std::net::IpAddr;

    /// All good: 25 C, no DC plug, PoE, network.
    const GOOD: SystemInputs = SystemInputs {
        temperature: Some(MilliCelsius(25_000)),
        barrel: false,
        dc: None,
        poe: true,
        network: true,
    };

    #[test]
    fn led_state_names() {
        for s in [LedState::Off, LedState::On, LedState::Blink] {
            assert_eq!(s.to_string().parse::<LedState>().unwrap(), s);
        }
        assert!("double".parse::<LedState>().is_err());
    }

    #[test]
    fn adc_scale_and_floor() {
        assert_eq!(AdcCount(0).millivolts(), Millivolts(0));
        // 199 counts: 2998 mV, below the floor.
        assert_eq!(AdcCount(199).millivolts(), Millivolts(0));
        // 200 counts: 3013 mV.
        assert_eq!(AdcCount(200).millivolts(), Millivolts(3013));
        assert_eq!(AdcCount(1023).millivolts(), Millivolts(15413));
        assert_eq!(AdcCount(-5).millivolts(), Millivolts(0));
    }

    #[test]
    fn temperature_edges() {
        let at = |t| {
            system_led(&SystemInputs {
                temperature: t,
                ..GOOD
            })
        };
        assert_eq!(at(Some(MilliCelsius(57221))), Some(LedState::On));
        assert_eq!(at(Some(MilliCelsius(57222))), Some(LedState::Blink));
        assert_eq!(at(None), Some(LedState::Blink));
    }

    #[test]
    fn hot_wins_over_unreadable_adc() {
        let i = SystemInputs {
            temperature: Some(MilliCelsius(60_000)),
            barrel: true,
            dc: None,
            ..GOOD
        };
        assert_eq!(system_led(&i), Some(LedState::Blink));
    }

    #[test]
    fn unreadable_adc_leaves_unchanged() {
        let i = SystemInputs {
            barrel: true,
            dc: None,
            ..GOOD
        };
        assert_eq!(system_led(&i), None);
        // Not read when the plug is out.
        let i = SystemInputs {
            barrel: false,
            dc: None,
            ..GOOD
        };
        assert_eq!(system_led(&i), Some(LedState::On));
    }

    /// The system LED with only DC, at a count.
    fn dc_only(count: i64) -> Option<LedState> {
        system_led(&SystemInputs {
            barrel: true,
            dc: Some(AdcCount(count)),
            poe: false,
            ..GOOD
        })
    }

    #[test]
    fn dc_edges() {
        // 464 counts: 6991 mV; 465: 7006 mV.
        assert_eq!(dc_only(464), Some(LedState::Blink));
        assert_eq!(dc_only(465), Some(LedState::On));
        // 929 counts: 13997 mV; 930: 14012 mV.
        assert_eq!(dc_only(929), Some(LedState::On));
        assert_eq!(dc_only(930), Some(LedState::Blink));
        assert_eq!(dc_only(0), Some(LedState::Blink));
    }

    #[test]
    fn dc_millivolt_edges() {
        let r = super::DC_MIN..=super::DC_MAX;
        assert!(!r.contains(&Millivolts(6999)));
        assert!(r.contains(&Millivolts(7000)));
        assert!(r.contains(&Millivolts(14000)));
        assert!(!r.contains(&Millivolts(14001)));
    }

    #[test]
    fn power_combinations() {
        let p = |barrel, count, poe| {
            system_led(&SystemInputs {
                barrel,
                dc: Some(AdcCount(count)),
                poe,
                ..GOOD
            })
        };
        // No input: yellow.
        assert_eq!(p(false, 0, false), Some(LedState::Blink));
        assert_eq!(p(false, 0, true), Some(LedState::On));
        assert_eq!(p(true, 800, false), Some(LedState::On));
        assert_eq!(p(true, 800, true), Some(LedState::On));
        // A bad DC input spoils good PoE.
        assert_eq!(p(true, 100, true), Some(LedState::Blink));
    }

    #[test]
    fn network_rule() {
        let i = SystemInputs {
            network: false,
            ..GOOD
        };
        assert_eq!(system_led(&i), Some(LedState::Blink));
        let a = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(network_good(true, &[a("192.168.1.5")]));
        assert!(!network_good(true, &[a("169.254.1.1")]));
        assert!(!network_good(true, &[a("169.254.255.255")]));
        assert!(network_good(true, &[a("169.253.255.255")]));
        assert!(network_good(true, &[a("169.255.0.0")]));
        assert!(network_good(true, &[a("169.254.1.1"), a("10.0.0.239")]));
        assert!(network_good(true, &[a("2001:db8::1")]));
        assert!(network_good(true, &[a("fe80::1"), a("fd00::1")]));
        assert!(!network_good(true, &[a("fe80::1")]));
        assert!(network_good(true, &[a("fe81::1")]));
        assert!(!network_good(true, &[]));
        assert!(!network_good(false, &[a("192.168.1.5")]));
    }

    fn tracking(leap_status: u16, reference: &str, stratum: u16) -> TrackingSummary {
        TrackingSummary {
            leap_status,
            reference: reference.to_owned(),
            stratum,
        }
    }

    #[test]
    fn ntp_unavailable_and_unsynchronized() {
        assert_eq!(ntp_led(None, || unreachable!()), LedState::Off);
        let t = tracking(3, "PPS", 1);
        assert_eq!(ntp_led(Some(&t), || unreachable!()), LedState::Off);
    }

    #[test]
    fn ntp_other_source_stratum_edge() {
        for leap in [0, 1, 2] {
            let t = tracking(leap, "192.0.2.1", 7);
            assert_eq!(ntp_led(Some(&t), || unreachable!()), LedState::Blink);
            let t = tracking(leap, "192.0.2.1", 8);
            assert_eq!(ntp_led(Some(&t), || unreachable!()), LedState::Off);
        }
        let t = tracking(0, "NMEA", 1);
        assert_eq!(ntp_led(Some(&t), || unreachable!()), LedState::Blink);
    }

    #[test]
    fn ntp_pps_jitter_edge() {
        let t = tracking(0, "PPS", 1);
        let with = |j: Option<i64>| ntp_led(Some(&t), || j.map(Nanoseconds));
        assert_eq!(with(Some(100_000)), LedState::On);
        assert_eq!(with(Some(100_001)), LedState::Blink);
        assert_eq!(with(Some(0)), LedState::On);
        // No PPS row, or sourcestats failed.
        assert_eq!(with(None), LedState::On);
    }

    #[test]
    fn jitter_truncates() {
        assert_eq!(
            Nanoseconds::from_seconds(1.000_009_9e-4),
            Nanoseconds(100_000)
        );
        assert_eq!(Nanoseconds::from_seconds(1.5e-4), Nanoseconds(150_000));
        assert_eq!(Nanoseconds::from_seconds(0.0), Nanoseconds(0));
        assert_eq!(Nanoseconds::from_seconds(-2.5e-9), Nanoseconds(-2));
        assert_eq!(
            Nanoseconds::from_seconds(f64::INFINITY),
            Nanoseconds(i64::MAX)
        );
    }
}
