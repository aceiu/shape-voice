use serde::Serialize;
use std::{
    collections::BTreeSet,
    net::{IpAddr, UdpSocket},
    ptr,
};

const ROUTE_PROBE_ADDR: &str = "192.0.2.1:80";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalIpInfo {
    ips: Vec<String>,
}

#[tauri::command]
pub async fn network_get_local_ips() -> Result<LocalIpInfo, String> {
    tauri::async_runtime::spawn_blocking(collect_local_ips)
        .await
        .map_err(|err| err.to_string())
}

fn collect_local_ips() -> LocalIpInfo {
    let mut default_outbound_ip: Option<String> = None;

    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        let _ = sock.connect(ROUTE_PROBE_ADDR);
        if let Ok(addr) = sock.local_addr() {
            match addr.ip() {
                IpAddr::V4(v4) if !v4.is_loopback() => default_outbound_ip = Some(v4.to_string()),
                IpAddr::V6(v6) if !v6.is_loopback() => default_outbound_ip = Some(v6.to_string()),
                _ => {}
            }
        }
    }

    let mut all_ips = BTreeSet::new();
    for ip in interface_addresses() {
        if !ip.is_loopback() {
            all_ips.insert(ip.to_string());
        }
    }
    let mut ordered = Vec::<String>::new();
    if let Some(default_ip) = default_outbound_ip {
        ordered.push(default_ip.clone());
        all_ips.remove(&default_ip);
    }
    ordered.extend(all_ips);

    LocalIpInfo { ips: ordered }
}

#[cfg(windows)]
fn interface_addresses() -> Vec<IpAddr> {
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR},
        NetworkManagement::{
            IpHelper::{GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH},
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6},
    };

    let mut size = 15 * 1024u32;
    loop {
        // u64 storage provides the alignment required by IP_ADAPTER_ADDRESSES_LH.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let head = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // On success the linked lists and socket addresses live in buffer.
        unsafe {
            match GetAdaptersAddresses(AF_UNSPEC.into(), 0, ptr::null(), head, &mut size) {
                ERROR_BUFFER_OVERFLOW => continue,
                NO_ERROR => {}
                _ => return Vec::new(),
            }
            let mut ips = Vec::new();
            let mut adapter = head;
            while let Some(entry) = adapter.as_ref() {
                adapter = entry.Next;
                if entry.OperStatus != IfOperStatusUp {
                    continue;
                }
                let mut node = entry.FirstUnicastAddress;
                while let Some(unicast) = node.as_ref() {
                    node = unicast.Next;
                    let addr = unicast.Address.lpSockaddr;
                    if let Some(socket) = addr.as_ref() {
                        match socket.sa_family {
                            AF_INET => {
                                let v4 = (*addr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                                ips.push(IpAddr::from(v4.to_ne_bytes()));
                            }
                            AF_INET6 => {
                                let v6 = (*addr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte;
                                ips.push(IpAddr::from(v6));
                            }
                            _ => {}
                        }
                    }
                }
            }
            return ips;
        }
    }
}

#[cfg(unix)]
fn interface_addresses() -> Vec<IpAddr> {
    let mut ips = Vec::new();
    let mut head = ptr::null_mut();
    // getifaddrs owns the list until freeifaddrs. The address family determines
    // which platform-specific sockaddr layout libc provides for each entry.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return ips;
        }
        let mut node = head;
        while let Some(entry) = node.as_ref() {
            node = entry.ifa_next;
            let addr = entry.ifa_addr;
            if !addr.is_null() {
                match i32::from((*addr).sa_family) {
                    libc::AF_INET => {
                        let v4 = (*addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr;
                        ips.push(IpAddr::from(v4.to_ne_bytes()));
                    }
                    libc::AF_INET6 => {
                        let v6 = (*addr.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr;
                        ips.push(IpAddr::from(v6));
                    }
                    _ => {}
                }
            }
        }
        libc::freeifaddrs(head);
    }
    ips
}
