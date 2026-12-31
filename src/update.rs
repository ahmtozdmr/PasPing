//! Açılışta yeni sürüm var mı diye bakar. Yalnızca haber verir; bir şey indirmez, kurmaz.
//!
//! GitHub, ".../releases/latest" adresini son sürümün sayfasına (".../tag/v0.5.0") yönlendirir;
//! sürüm bu yönlendirmeden okunur. API kullanılmaz: aynı ağdan saatte 60 istekle sınırlıdır.

use std::ffi::c_void;
use std::fmt;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::w;

use crate::ui::wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u16; 3]);

impl Version {
    /// "0.5.0" ya da "v0.5.0"
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
        let mut v = [0; 3];
        for n in &mut v {
            *n = parts.next()?.parse().ok()?;
        }
        parts.next().is_none().then_some(Self(v))
    }

    /// Pencere iletisiyle taşımak için
    pub fn pack(self) -> usize {
        self.0.iter().fold(0, |all, n| all << 16 | usize::from(*n))
    }

    pub fn unpack(all: usize) -> Self {
        Self([32, 16, 0].map(|shift| (all >> shift) as u16))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// Bu sürümden yenisi yayımlandıysa onu döner. İnternet yoksa ya da yanıt anlaşılmazsa `None`.
/// Yanıtı bekler; ayrı iş parçacığında çağrılmalıdır.
pub fn newer() -> Option<Version> {
    let page = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
    let latest = tag_version(&redirect_of(page)?)?;
    (latest > Version::parse(env!("CARGO_PKG_VERSION"))?).then_some(latest)
}

/// "https://github.com/.../releases/tag/v0.5.0" -> 0.5.0
fn tag_version(url: &str) -> Option<Version> {
    Version::parse(url.rsplit_once("/releases/tag/")?.1)
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Option<Self> {
        (!h.is_null()).then_some(Self(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Adresin yönlendirdiği yer. Sistemdeki proxy ayarı kullanılır; sertifika denetlenir.
fn redirect_of(url: &str) -> Option<String> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("PasPing"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000);
        let server = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0))?;
        let path = wide(&format!("/{path}"));
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("HEAD"), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let mut location = [0u16; 512];
        let mut bytes = size_of_val(&location) as u32;
        let ok = WinHttpSetOption(request.0, WINHTTP_OPTION_REDIRECT_POLICY, (&raw const never).cast(), 4) != 0
            && WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(request.0, null_mut()) != 0
            && WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, null(), location.as_mut_ptr().cast(), &mut bytes, null_mut()) != 0;
        ok.then(|| String::from_utf16_lossy(&location[..bytes as usize / 2]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let v = |s| Version::parse(s);
        assert!(v("0.10.0") > v("0.9.9") && v("v1.0.0") > v("0.99.99") && v("v0.5.0") == v("0.5.0"));
        for bad in ["", "v", "1.2", "1.2.3.4", "1.2.x", "0.5.0-beta", "0.5.0/../x", "99999.0.0"] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert_eq!(Version::unpack(v("1.20.300").unwrap().pack()).to_string(), "1.20.300");
        assert_eq!(tag_version("https://github.com/a/b/releases/tag/v0.5.0"), v("0.5.0"));
        // Hiç release yoksa GitHub ".../releases" sayfasına yönlendirir.
        assert_eq!(tag_version("https://github.com/a/b/releases"), None);
    }
}
