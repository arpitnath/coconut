//! Listening TCP ports, read from a process's open sockets through `libproc`.
use std::ffi::{c_int, c_void};
use std::mem;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr;

use libc::{PROC_PIDLISTFDS, PROX_FDTYPE_SOCKET, proc_fdinfo, proc_pidfdinfo, proc_pidinfo};

use super::ports::ListeningPort;

// From `<sys/proc_info.h>`; `libc` does not expose them.
const PROC_PIDFDSOCKETINFO: c_int = 3;
const SOCKINFO_TCP: i32 = 2;
const TSI_S_LISTEN: i32 = 1;
const INI_IPV6: u8 = 0x2;
/// Files can open while they are being listed.
const EXTRA_FD_SLOTS: usize = 16;

/// `struct socket_fdinfo`, keeping only the fields read here. The byte arrays stand in for the
/// fields in between, so every offset matches the C layout.
#[repr(C)]
struct SocketFdInfo {
    _file_and_socket_header: [u8; 256],
    kind: i32,
    _reserved: u32,
    tcp: TcpSockInfo,
    _rest_of_protocol_union: [u8; 408],
}

/// `struct tcp_sockinfo`.
#[repr(C)]
struct TcpSockInfo {
    _foreign_port: i32,
    /// In network byte order.
    local_port: i32,
    _generation_flags_and_flow: [u8; 16],
    ip_version: u8,
    _ttl_and_reserved: [u8; 7],
    _foreign_address: [u8; 16],
    /// An IPv6 address, or an IPv4 address in the last four bytes.
    local_address: [u8; 16],
    _ip_options: [u8; 16],
    state: i32,
    _timers_and_handles: [u8; 36],
}

const _: () = assert!(mem::size_of::<SocketFdInfo>() == 792);

/// Sorted, with no repeats.
pub(super) fn listening_ports(pid: u32) -> Vec<ListeningPort> {
    let mut ports: Vec<_> = socket_fds(pid)
        .into_iter()
        .filter_map(|fd| socket_info(pid, fd))
        .filter(|info| info.kind == SOCKINFO_TCP && info.tcp.state == TSI_S_LISTEN)
        .map(|info| ListeningPort::new(local_address(&info.tcp), local_port(&info.tcp)))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

fn socket_fds(pid: u32) -> Vec<c_int> {
    // SAFETY: with no buffer the kernel only reports how many bytes the list needs.
    let needed = unsafe { proc_pidinfo(pid as c_int, PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let capacity = needed as usize / mem::size_of::<proc_fdinfo>() + EXTRA_FD_SLOTS;
    let mut fds = Vec::<proc_fdinfo>::with_capacity(capacity);
    // SAFETY: the buffer's exact size is passed, so the kernel cannot write past it, and only the
    // entries it reports writing are kept.
    unsafe {
        let written = proc_pidinfo(
            pid as c_int,
            PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr() as *mut c_void,
            (capacity * mem::size_of::<proc_fdinfo>()) as c_int,
        );
        fds.set_len(written.max(0) as usize / mem::size_of::<proc_fdinfo>());
    }
    fds.into_iter()
        .filter(|fd| fd.proc_fdtype == PROX_FDTYPE_SOCKET as u32)
        .map(|fd| fd.proc_fd)
        .collect()
}

fn socket_info(pid: u32, fd: c_int) -> Option<SocketFdInfo> {
    let size = mem::size_of::<SocketFdInfo>() as c_int;
    // SAFETY: `SocketFdInfo` matches the C struct's size and is zeroed first, and the kernel
    // writes at most `size` bytes.
    unsafe {
        let mut info: SocketFdInfo = mem::zeroed();
        let written = proc_pidfdinfo(
            pid as c_int,
            fd,
            PROC_PIDFDSOCKETINFO,
            &mut info as *mut SocketFdInfo as *mut c_void,
            size,
        );
        (written == size).then_some(info)
    }
}

fn local_port(tcp: &TcpSockInfo) -> u16 {
    u16::from_be(tcp.local_port as u16)
}

fn local_address(tcp: &TcpSockInfo) -> IpAddr {
    let bytes = tcp.local_address;
    if tcp.ip_version & INI_IPV6 != 0 {
        IpAddr::V6(Ipv6Addr::from(bytes))
    } else {
        IpAddr::V4(Ipv4Addr::new(bytes[12], bytes[13], bytes[14], bytes[15]))
    }
}

#[cfg(test)]
#[path = "ports_macos_tests.rs"]
mod tests;
