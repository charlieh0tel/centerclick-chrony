//! The network test (`end0` `LOWER_UP` and an address), from rtnetlink.
//! A socket in the link and address groups wakes the loop on a change;
//! the state is then read afresh by a dump on a second socket, so no
//! change and no lost notification (`ENOBUFS`) can leave it stale.

use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;

use netlink_packet_core::NLM_F_DUMP;
use netlink_packet_core::NLM_F_REQUEST;
use netlink_packet_core::NetlinkHeader;
use netlink_packet_core::NetlinkMessage;
use netlink_packet_core::NetlinkPayload;
use netlink_packet_route::RouteNetlinkMessage;
use netlink_packet_route::address::AddressAttribute;
use netlink_packet_route::address::AddressMessage;
use netlink_packet_route::link::LinkAttribute;
use netlink_packet_route::link::LinkFlags;
use netlink_packet_route::link::LinkMessage;
use nix::errno::Errno;
use nix::libc::RTMGRP_IPV4_IFADDR;
use nix::libc::RTMGRP_IPV6_IFADDR;
use nix::libc::RTMGRP_LINK;
use nix::sys::socket::AddressFamily;
use nix::sys::socket::MsgFlags;
use nix::sys::socket::NetlinkAddr;
use nix::sys::socket::SockFlag;
use nix::sys::socket::SockProtocol;
use nix::sys::socket::SockType;
use nix::sys::socket::bind;
use nix::sys::socket::recv;
use nix::sys::socket::send;
use nix::sys::socket::socket;
use thiserror::Error;

use crate::rules::network_good;

/// The interface the network test checks.
const INTERFACE: &str = "end0";
/// Receive buffer: the kernel sends dump replies of up to 32 KiB.
const RECEIVE_SIZE: usize = 64 * 1024;
/// Netlink message alignment.
const ALIGN: usize = 4;

/// An rtnetlink failure.
#[derive(Debug, Error)]
pub(crate) enum NetError {
    #[error("netlink socket")]
    Socket(#[source] Errno),
    #[error("netlink message")]
    Decode(#[source] netlink_packet_core::DecodeError),
    #[error("netlink dump")]
    Dump(#[source] std::io::Error),
    #[error("netlink dump: unexpected end of data")]
    Truncated,
}

/// A rtnetlink socket, unbound.
fn route_socket(flags: SockFlag) -> Result<OwnedFd, NetError> {
    socket(
        AddressFamily::Netlink,
        SockType::Raw,
        flags | SockFlag::SOCK_CLOEXEC,
        SockProtocol::NetlinkRoute,
    )
    .map_err(NetError::Socket)
}

/// A non-blocking socket in the link and IPv4 and IPv6 address groups.
pub(crate) fn subscribe() -> Result<OwnedFd, NetError> {
    let fd = route_socket(SockFlag::SOCK_NONBLOCK)?;
    let groups = RTMGRP_LINK | RTMGRP_IPV4_IFADDR | RTMGRP_IPV6_IFADDR;
    bind(
        fd.as_raw_fd(),
        &NetlinkAddr::new(0, u32::try_from(groups).expect("group bits are positive")),
    )
    .map_err(NetError::Socket)?;
    Ok(fd)
}

/// Discard the notifications queued on [`subscribe`]'s socket.
pub(crate) fn drain(fd: &OwnedFd) -> Result<(), NetError> {
    let mut buffer = vec![0; RECEIVE_SIZE];
    loop {
        match recv(fd.as_raw_fd(), &mut buffer, MsgFlags::empty()) {
            // Overflow: notifications lost; the dump that follows reads
            // the state afresh.
            Ok(_) | Err(Errno::ENOBUFS) => {}
            Err(Errno::EAGAIN) => return Ok(()),
            Err(e) => return Err(NetError::Socket(e)),
        }
    }
}

/// Send a dump request; the messages of the reply.
fn dump(fd: &OwnedFd, request: RouteNetlinkMessage) -> Result<Vec<RouteNetlinkMessage>, NetError> {
    let mut header = NetlinkHeader::default();
    header.flags = NLM_F_REQUEST | NLM_F_DUMP;
    let mut message = NetlinkMessage::new(header, NetlinkPayload::InnerMessage(request));
    message.finalize();
    let mut out = vec![0; message.buffer_len()];
    message.serialize(&mut out);
    send(fd.as_raw_fd(), &out, MsgFlags::empty()).map_err(NetError::Socket)?;

    let mut buffer = vec![0; RECEIVE_SIZE];
    let mut messages = Vec::new();
    loop {
        let len = recv(fd.as_raw_fd(), &mut buffer, MsgFlags::empty()).map_err(NetError::Socket)?;
        if len == 0 {
            return Err(NetError::Truncated);
        }
        let mut rest = &buffer[..len];
        while !rest.is_empty() {
            let m = NetlinkMessage::<RouteNetlinkMessage>::deserialize(rest)
                .map_err(NetError::Decode)?;
            let size = usize::try_from(m.header.length)
                .map_err(|_| NetError::Truncated)?
                .next_multiple_of(ALIGN);
            if size == 0 {
                return Err(NetError::Truncated);
            }
            rest = rest.get(size..).unwrap_or_default();
            match m.payload {
                NetlinkPayload::Done(_) => return Ok(messages),
                NetlinkPayload::Error(e) if e.code.is_some() => {
                    return Err(NetError::Dump(e.to_io()));
                }
                NetlinkPayload::InnerMessage(inner) => messages.push(inner),
                _ => {}
            }
        }
    }
}

/// The index of [`INTERFACE`] and whether it is `LOWER_UP`.
fn interface_link(links: &[LinkMessage]) -> Option<(u32, bool)> {
    links
        .iter()
        .find(|l| {
            l.attributes
                .iter()
                .any(|a| matches!(a, LinkAttribute::IfName(n) if n == INTERFACE))
        })
        .map(|l| (l.header.index, l.header.flags.contains(LinkFlags::LowerUp)))
}

/// The addresses on the interface with this index.
fn interface_addresses(index: u32, addresses: &[AddressMessage]) -> Vec<IpAddr> {
    addresses
        .iter()
        .filter(|a| a.header.index == index)
        .flat_map(|a| &a.attributes)
        .filter_map(|a| match a {
            AddressAttribute::Address(ip) | AddressAttribute::Local(ip) => Some(*ip),
            _ => None,
        })
        .collect()
}

/// The network test, from a link dump and an address dump.
fn test(links: &[LinkMessage], addresses: &[AddressMessage]) -> bool {
    interface_link(links).is_some_and(|(index, lower_up)| {
        network_good(lower_up, &interface_addresses(index, addresses))
    })
}

/// The network test, read now.
pub(crate) fn read() -> Result<bool, NetError> {
    let fd = route_socket(SockFlag::empty())?;
    let links: Vec<LinkMessage> = dump(&fd, RouteNetlinkMessage::GetLink(LinkMessage::default()))?
        .into_iter()
        .filter_map(|m| match m {
            RouteNetlinkMessage::NewLink(l) => Some(l),
            _ => None,
        })
        .collect();
    let addresses: Vec<AddressMessage> = dump(
        &fd,
        RouteNetlinkMessage::GetAddress(AddressMessage::default()),
    )?
    .into_iter()
    .filter_map(|m| match m {
        RouteNetlinkMessage::NewAddress(a) => Some(a),
        _ => None,
    })
    .collect();
    Ok(test(&links, &addresses))
}

#[cfg(test)]
mod tests {
    use super::test;
    use netlink_packet_route::AddressFamily;
    use netlink_packet_route::address::AddressAttribute;
    use netlink_packet_route::address::AddressMessage;
    use netlink_packet_route::link::LinkAttribute;
    use netlink_packet_route::link::LinkFlags;
    use netlink_packet_route::link::LinkMessage;
    use std::net::IpAddr;

    fn link(index: u32, name: &str, flags: LinkFlags) -> LinkMessage {
        let mut l = LinkMessage::default();
        l.header.index = index;
        l.header.flags = flags;
        l.attributes.push(LinkAttribute::IfName(name.to_owned()));
        l
    }

    fn address(index: u32, ip: &str) -> AddressMessage {
        let ip: IpAddr = ip.parse().unwrap();
        let mut a = AddressMessage::default();
        a.header.index = index;
        a.header.family = match ip {
            IpAddr::V4(_) => AddressFamily::Inet,
            IpAddr::V6(_) => AddressFamily::Inet6,
        };
        a.attributes.push(AddressAttribute::Address(ip));
        a
    }

    fn up() -> LinkFlags {
        LinkFlags::Up | LinkFlags::Running | LinkFlags::LowerUp
    }

    #[test]
    fn end0_up_with_address() {
        let links = [link(1, "lo", up()), link(2, "end0", up())];
        assert!(test(&links, &[address(2, "192.168.1.9")]));
        assert!(test(
            &links,
            &[address(2, "fe80::1"), address(2, "2001:db8::9")]
        ));
    }

    #[test]
    fn end0_link_local_only_or_other_interface() {
        let links = [link(1, "lo", up()), link(2, "end0", up())];
        assert!(!test(&links, &[address(2, "fe80::1")]));
        assert!(!test(&links, &[address(1, "127.0.0.1"), address(1, "::1")]));
        assert!(!test(&links, &[]));
    }

    #[test]
    fn end0_lower_down_or_missing() {
        let links = [link(2, "end0", LinkFlags::Up)];
        assert!(!test(&links, &[address(2, "192.168.1.9")]));
        let links = [link(1, "lo", up()), link(3, "end1", up())];
        assert!(!test(&links, &[address(3, "192.168.1.9")]));
    }
}
