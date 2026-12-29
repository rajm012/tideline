//! Slow lookups (network name, signal, ping, Windows' usage history), off the UI thread.
use crate::{dates, store::Bytes};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Foundation::DateTime;
use windows::Networking::Connectivity::*;
use windows::Win32::NetworkManagement::IpHelper::*;

#[derive(Default, Clone)]
pub struct Info {
    pub name: String,
    pub bars: Option<u8>,
    pub online: bool,
    pub ping_ms: Option<u32>,
    pub history: Option<BTreeMap<i32, Bytes>>,
}

#[derive(Default)]
pub struct Shared {
    pub info: Mutex<Info>,
    /// Ping only while someone is looking, so the monitor itself uses no data.
    pub watching: AtomicBool,
}

pub fn spawn(import_history: bool) -> Arc<Shared> {
    let shared = Arc::new(Shared::default());
    let s = shared.clone();
    std::thread::spawn(move || {
        if import_history {
            let h = windows_history().unwrap_or_default();
            s.info.lock().unwrap().history = Some(h);
        }
        let mut tick = 0u32;
        let mut was_watching = false;
        loop {
            let watching = s.watching.load(Ordering::Relaxed);
            if tick % 5 == 0 || (watching && !was_watching) {
                let (name, bars, online) = profile().unwrap_or_default();
                let ping_ms = if watching { ping() } else { None };
                let mut i = s.info.lock().unwrap();
                (i.name, i.bars, i.online, i.ping_ms) = (name, bars, online, ping_ms);
            }
            was_watching = watching;
            tick = tick.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    shared
}

fn profile() -> windows::core::Result<(String, Option<u8>, bool)> {
    let p = NetworkInformation::GetInternetConnectionProfile()?;
    let online = p.GetNetworkConnectivityLevel()? == NetworkConnectivityLevel::InternetAccess;
    let bars = p.GetSignalBars().and_then(|b| b.Value()).ok();
    Ok((p.ProfileName()?.to_string(), bars, online))
}

fn ping() -> Option<u32> {
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let data = [0u8; 16];
        let mut reply = [0u64; 32];
        let n = IcmpSendEcho(
            h,
            u32::from_ne_bytes([1, 1, 1, 1]),
            data.as_ptr() as _,
            data.len() as u16,
            None,
            reply.as_mut_ptr() as _,
            std::mem::size_of_val(&reply) as u32,
            1500,
        );
        let _ = IcmpCloseHandle(h);
        let r = &*(reply.as_ptr() as *const ICMP_ECHO_REPLY);
        (n > 0 && r.Status == 0).then_some(r.RoundTripTime)
    }
}

/// Windows remembers up to 60 days of usage per network. Used once, on first
/// launch, so the history does not start empty.
pub fn windows_history() -> windows::core::Result<BTreeMap<i32, Bytes>> {
    const DAY: i64 = 864_000_000_000;
    const BACK: i64 = 59;
    let (now, midnight) = dates::now_and_midnight();
    let today = dates::today();
    let states = NetworkUsageStates { Roaming: TriStates::DoNotCare, Shared: TriStates::DoNotCare };
    let mut out: BTreeMap<i32, Bytes> = BTreeMap::new();
    for p in NetworkInformation::GetConnectionProfiles()? {
        let list = p
            .GetNetworkUsageAsync(
                DateTime { UniversalTime: midnight - BACK * DAY },
                DateTime { UniversalTime: now },
                DataUsageGranularity::PerDay,
                states,
            )
            .and_then(|op| op.join());
        let Ok(list) = list else { continue };
        for (i, u) in list.into_iter().enumerate() {
            let b = (u.BytesReceived()?, u.BytesSent()?);
            let day = today - BACK as i32 + i as i32;
            if b != (0, 0) && day <= today {
                let e = out.entry(day).or_default();
                e.0 += b.0;
                e.1 += b.1;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "prints this PC's Windows usage history"]
    fn live() {
        println!("ping {:?}", super::ping());
        let h = super::windows_history().unwrap();
        for (d, b) in &h {
            println!("{} {} down {:?} up {:?}", crate::dates::iso(*d), crate::dates::weekday(*d), crate::store::size(b.0), crate::store::size(b.1));
        }
    }
}
