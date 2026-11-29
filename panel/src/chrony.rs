//! chronyd's state, through its command socket
//! (`/run/chrony/chronyd.sock`), as `chronyc -n -c tracking` and
//! `sourcestats` give it.

use std::io;
use std::time::Duration;

use chrony_candm::ClientOptions;
use chrony_candm::blocking_query_uds;
use chrony_candm::common::ChronyAddr;
use chrony_candm::reply::ReplyBody;
use chrony_candm::reply::Status;
use chrony_candm::request::RequestBody;
use chrony_candm::request::SourceStats;
use thiserror::Error;

use crate::rules::Nanoseconds;
use crate::rules::PPS_REFERENCE;
use crate::rules::TrackingSummary;

/// One try, 1 s: the panel's loop waits on each query.
const OPTIONS: ClientOptions = ClientOptions {
    timeout: Duration::from_secs(1),
    n_tries: 1,
};

/// A chrony query that failed.
#[derive(Debug, Error)]
pub(crate) enum ChronyError {
    #[error("chronyd command socket")]
    Socket(#[from] io::Error),
    #[error("chronyd replied status {0}")]
    Status(u16),
    #[error("chronyd sent an unexpected reply")]
    Reply,
}

fn query(request: RequestBody) -> Result<ReplyBody, ChronyError> {
    let reply = blocking_query_uds(request, OPTIONS)?;
    if reply.status == Status::Success {
        Ok(reply.body)
    } else {
        Err(ChronyError::Status(u16::from(reply.status)))
    }
}

/// The printable characters of a reference ID (chrony
/// `UTI_RefidToString`).
fn refid_name(ref_id: u32) -> String {
    ref_id
        .to_be_bytes()
        .iter()
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|&b| char::from(b))
        .collect()
}

/// A source's name as `chronyc -n` prints it: its address, or for a
/// reference clock its reference ID.
fn reference_name(ref_id: u32, address: ChronyAddr) -> String {
    match address {
        ChronyAddr::Unspec => refid_name(ref_id),
        ChronyAddr::V4(a) => a.to_string(),
        ChronyAddr::V6(a) => a.to_string(),
        ChronyAddr::Id(id) => format!("ID#{id:010}"),
    }
}

/// `tracking`: leap status, reference name, stratum.
pub(crate) fn tracking() -> Result<TrackingSummary, ChronyError> {
    match query(RequestBody::Tracking)? {
        ReplyBody::Tracking(t) => Ok(TrackingSummary {
            leap_status: t.leap_status,
            reference: reference_name(t.ref_id, t.ip_addr),
            stratum: t.stratum,
        }),
        _ => Err(ChronyError::Reply),
    }
}

/// The std dev of the first source named PPS (`sourcestats`); `None` if
/// there is none.
pub(crate) fn pps_jitter() -> Result<Option<Nanoseconds>, ChronyError> {
    let ReplyBody::NSources(n) = query(RequestBody::NSources)? else {
        return Err(ChronyError::Reply);
    };
    for index in 0..n.n_sources {
        let ReplyBody::SourceStats(s) = query(RequestBody::SourceStats(SourceStats { index }))?
        else {
            return Err(ChronyError::Reply);
        };
        if reference_name(s.ref_id, s.ip_addr) == PPS_REFERENCE {
            return Ok(Some(Nanoseconds::from_seconds(f64::from(s.sd))));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::reference_name;
    use chrony_candm::common::ChronyAddr;
    use std::net::Ipv4Addr;
    use std::net::Ipv6Addr;

    #[test]
    fn reference_names() {
        assert_eq!(reference_name(0x5050_5300, ChronyAddr::Unspec), "PPS");
        assert_eq!(reference_name(0x4e4d_4541, ChronyAddr::Unspec), "NMEA");
        assert_eq!(reference_name(0x0050_0a53, ChronyAddr::Unspec), "PS");
        assert_eq!(reference_name(0, ChronyAddr::Unspec), "");
        assert_eq!(
            reference_name(0x5050_5300, ChronyAddr::V4(Ipv4Addr::new(192, 0, 2, 1))),
            "192.0.2.1"
        );
        assert_eq!(
            reference_name(0, ChronyAddr::V6(Ipv6Addr::LOCALHOST)),
            "::1"
        );
        assert_eq!(reference_name(0, ChronyAddr::Id(7)), "ID#0000000007");
    }
}
