use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::PathBuf;

use freedesk_core::lan::{
    directed_broadcast_ipv4, is_valid_lan_ipv4, is_virtual_adapter_name, MAX_LAN_IPS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanInterface {
    pub ip: Ipv4Addr,
    pub prefix_len: u8,
    pub broadcast: Ipv4Addr,
    pub name: String,
}

#[cfg(windows)]
pub fn read_windows_machine_guid() -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_SUBKEY_WOW6464KEY: u32 = 0x0001_0000;

    let sub_key: Vec<u16> = "SOFTWARE\\Microsoft\\Cryptography\0".encode_utf16().collect();
    let value_name: Vec<u16> = "MachineGuid\0".encode_utf16().collect();
    let mut buf = [0u16; 128];
    let mut byte_len = (buf.len() * std::mem::size_of::<u16>()) as u32;

    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            sub_key.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut byte_len,
        )
    };
    if status != 0 || byte_len < 4 {
        return None;
    }
    let u16_len = (byte_len as usize / 2).min(buf.len());
    let end = buf[..u16_len].iter().position(|&c| c == 0).unwrap_or(u16_len);
    let guid = String::from_utf16_lossy(&buf[..end]).trim().to_ascii_lowercase();
    if guid.len() >= 8 {
        Some(guid)
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn read_windows_machine_guid() -> Option<String> {
    None
}

pub fn load_or_create_machine_id() -> String {
    if let Some(guid) = read_windows_machine_guid() {
        return format!("win-{guid}");
    }
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join("FreeDesk").join("lan-device-id.txt");
    if let Ok(raw) = fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let generated = format!("lan-{}", uuid::Uuid::new_v4());
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&path, &generated);
    generated
}

#[cfg(windows)]
mod win_adapters {
    use super::*;

    const AF_INET: u32 = 2;
    const GAA_FLAG_SKIP_ANYCAST: u32 = 0x0002;
    const GAA_FLAG_SKIP_MULTICAST: u32 = 0x0004;
    const GAA_FLAG_SKIP_DNS_SERVER: u32 = 0x0008;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const NO_ERROR: u32 = 0;
    const IF_OPER_STATUS_UP: i32 = 1;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_TUNNEL: u32 = 131;

    #[repr(C)]
    struct SockAddr {
        sa_family: u16,
        sa_data: [u8; 14],
    }

    #[repr(C)]
    struct SockAddrIn {
        sin_family: u16,
        sin_port: u16,
        sin_addr: [u8; 4],
        sin_zero: [u8; 8],
    }

    #[repr(C)]
    struct SocketAddress {
        lp_sockaddr: *mut SockAddr,
        i_sockaddr_length: i32,
    }

    #[repr(C)]
    struct IpAdapterUnicastAddress {
        length: u32,
        flags: u32,
        next: *mut IpAdapterUnicastAddress,
        address: SocketAddress,
        prefix_origin: i32,
        suffix_origin: i32,
        dad_state: i32,
        valid_lifetime: u32,
        preferred_lifetime: u32,
        lease_lifetime: u32,
        on_link_prefix_length: u8,
    }

    #[repr(C)]
    struct IpAdapterAddresses {
        length: u32,
        if_index: u32,
        next: *mut IpAdapterAddresses,
        adapter_name: *mut u8,
        first_unicast_address: *mut IpAdapterUnicastAddress,
        first_anycast_address: *mut c_void,
        first_multicast_address: *mut c_void,
        first_dns_server_address: *mut c_void,
        dns_suffix: *mut u16,
        description: *mut u16,
        friendly_name: *mut u16,
        physical_address: [u8; 8],
        physical_address_length: u32,
        flags: u32,
        mtu: u32,
        if_type: u32,
        oper_status: i32,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetAdaptersAddresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            adapter_addresses: *mut IpAdapterAddresses,
            size_pointer: *mut u32,
        ) -> u32;
    }

    unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 && len < 512 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }

    pub fn enumerate_physical_lan_interfaces() -> Vec<LanInterface> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut buf_len: u32 = 16 * 1024;
        let mut buf = vec![0u8; buf_len as usize];

        let mut ret = unsafe {
            GetAdaptersAddresses(
                AF_INET,
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut IpAdapterAddresses,
                &mut buf_len,
            )
        };

        if ret == ERROR_BUFFER_OVERFLOW && buf_len > 0 {
            buf.resize(buf_len as usize, 0);
            ret = unsafe {
                GetAdaptersAddresses(
                    AF_INET,
                    flags,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr() as *mut IpAdapterAddresses,
                    &mut buf_len,
                )
            };
        }

        if ret != NO_ERROR {
            return Vec::new();
        }

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = buf.as_ptr() as *const IpAdapterAddresses;

        while !cur.is_null() {
            let adapter = unsafe { &*cur };
            if adapter.oper_status == IF_OPER_STATUS_UP
                && adapter.if_type != IF_TYPE_SOFTWARE_LOOPBACK
                && adapter.if_type != IF_TYPE_TUNNEL
            {
                let friendly = unsafe { wide_ptr_to_string(adapter.friendly_name) };
                let desc = unsafe { wide_ptr_to_string(adapter.description) };
                if !is_virtual_adapter_name(&friendly) && !is_virtual_adapter_name(&desc) {
                    let mut u = adapter.first_unicast_address;
                    while !u.is_null() {
                        let unicast = unsafe { &*u };
                        if !unicast.address.lp_sockaddr.is_null()
                            && unicast.address.i_sockaddr_length
                                >= std::mem::size_of::<SockAddrIn>() as i32
                        {
                            let sa = unsafe { &*unicast.address.lp_sockaddr };
                            if sa.sa_family == AF_INET as u16 {
                                let sin = unsafe {
                                    &*(unicast.address.lp_sockaddr as *const SockAddrIn)
                                };
                                let ip = Ipv4Addr::from(sin.sin_addr);
                                if is_valid_lan_ipv4(ip) && seen.insert(ip) {
                                    let prefix = if (1..=30).contains(&unicast.on_link_prefix_length)
                                    {
                                        unicast.on_link_prefix_length
                                    } else {
                                        24
                                    };
                                    let broadcast = directed_broadcast_ipv4(ip, prefix)
                                        .unwrap_or(Ipv4Addr::BROADCAST);
                                    out.push(LanInterface {
                                        ip,
                                        prefix_len: prefix,
                                        broadcast,
                                        name: if friendly.is_empty() {
                                            desc.clone()
                                        } else {
                                            friendly.clone()
                                        },
                                    });
                                    if out.len() >= MAX_LAN_IPS {
                                        return out;
                                    }
                                }
                            }
                        }
                        u = unicast.next;
                    }
                }
            }
            cur = adapter.next;
        }

        out
    }
}

pub fn collect_lan_interfaces() -> Vec<LanInterface> {
    #[cfg(windows)]
    let mut list = win_adapters::enumerate_physical_lan_interfaces();
    #[cfg(not(windows))]
    let mut list: Vec<LanInterface> = Vec::new();

    if list.is_empty() {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("223.5.5.5:80").is_ok() {
                if let Ok(std::net::SocketAddr::V4(local)) = sock.local_addr() {
                    let ip = *local.ip();
                    if is_valid_lan_ipv4(ip) {
                        let broadcast =
                            directed_broadcast_ipv4(ip, 24).unwrap_or(Ipv4Addr::BROADCAST);
                        list.push(LanInterface {
                            ip,
                            prefix_len: 24,
                            broadcast,
                            name: "Primary".to_string(),
                        });
                    }
                }
            }
        }
    }

    list
}

pub fn collect_lan_ip_strings() -> Vec<String> {
    collect_lan_interfaces()
        .into_iter()
        .map(|i| i.ip.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerated_lan_interfaces_only_contain_valid_private_ipv4() {
        let ifaces = collect_lan_interfaces();
        for iface in &ifaces {
            assert!(
                is_valid_lan_ipv4(iface.ip),
                "unexpected invalid LAN ip {} on {}",
                iface.ip,
                iface.name
            );
            assert!(!is_virtual_adapter_name(&iface.name));
        }
    }
}
