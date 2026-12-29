//! Windows ICMP API'si. Yönetici yetkisi gerektirmez.

use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::ptr::null;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE, SYSTEMTIME};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::engine::{Net, Reply, Stamp};

pub struct Windows;

impl Net for Windows {
    fn ping(&self, ip: Ipv4Addr, timeout_ms: u32) -> Result<Reply, u32> {
        let data = [0x61u8; 32];
        let mut buf = [0u64; 64]; // ICMP_ECHO_REPLY + veri + ICMP hata payı, 8 bayt hizalı
        unsafe {
            let handle = IcmpCreateFile();
            if handle == INVALID_HANDLE_VALUE {
                return Err(GetLastError());
            }
            let replies = IcmpSendEcho(
                handle,
                u32::from_ne_bytes(ip.octets()),
                data.as_ptr().cast(),
                data.len() as u16,
                null(),
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as u32,
                timeout_ms,
            );
            let error = GetLastError();
            IcmpCloseHandle(handle);
            if replies == 0 {
                return Err(if error == 0 { IP_REQ_TIMED_OUT } else { error });
            }
            let reply = &*buf.as_ptr().cast::<ICMP_ECHO_REPLY>();
            match reply.Status {
                IP_SUCCESS => Ok(Reply { ms: reply.RoundTripTime, ttl: reply.Options.Ttl }),
                status => Err(status),
            }
        }
    }

    fn resolve(&self, name: &str) -> Option<Ipv4Addr> {
        (name, 0).to_socket_addrs().ok()?.find_map(|a| match a {
            SocketAddr::V4(a) => Some(*a.ip()),
            SocketAddr::V6(_) => None,
        })
    }

    /// Yalnızca bağlantı kurulup kapatılır, veri gönderilmez.
    fn connect(&self, ip: Ipv4Addr, port: u16, timeout_ms: u32) -> bool {
        TcpStream::connect_timeout(&(ip, port).into(), Duration::from_millis(timeout_ms.into())).is_ok()
    }

    fn now(&self) -> Stamp {
        let mut t = SYSTEMTIME::default();
        unsafe { GetLocalTime(&mut t) };
        [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond]
    }
}

pub fn error_text(code: u32) -> String {
    match code {
        IP_REQ_TIMED_OUT => "Zaman aşımı".into(),
        IP_DEST_NET_UNREACHABLE => "Ağa ulaşılamıyor".into(),
        IP_DEST_HOST_UNREACHABLE => "Hosta ulaşılamıyor".into(),
        IP_TTL_EXPIRED_TRANSIT => "TTL doldu".into(),
        1231 => "Ağ bağlantısı yok".into(), // ERROR_NETWORK_UNREACHABLE
        c => format!("Hata {c}"),
    }
}
