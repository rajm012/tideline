//! Reads Windows' own per-adapter byte counters and turns them into internet usage.
use std::collections::HashMap;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC};

#[derive(Clone, Debug, Default)]
pub struct Iface {
    pub luid: u64,
    pub index: u32,
    pub kind: u32,
    pub physical: bool,
    pub up: bool,
    pub link_bps: u64,
    pub down: u64,
    pub up_bytes: u64,
}

impl Iface {
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            71 => "Wi-Fi",
            6 => "Ethernet",
            243 | 244 => "Mobile data",
            _ => "Network",
        }
    }
}

pub struct Snapshot {
    pub ifaces: Vec<Iface>,
    /// Adapters that currently have a default route, i.e. lead to the internet.
    pub routed: Vec<u64>,
    pub best_index: u32,
}

pub fn snapshot() -> Option<Snapshot> {
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 {
            return None;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let ifaces = rows
            .iter()
            .filter(|r| r.Type != 24)
            .map(|r| {
                Iface {
                    luid: r.InterfaceLuid.Value,
                    index: r.InterfaceIndex,
                    kind: r.Type,
                    physical: r.InterfaceAndOperStatusFlags._bitfield & 0b100 != 0,
                    up: r.OperStatus.0 == 1,
                    link_bps: r.ReceiveLinkSpeed,
                    down: r.InOctets,
                    up_bytes: r.OutOctets,
                }
            })
            .collect();
        FreeMibTable(table as _);

        let mut routes = std::ptr::null_mut();
        if GetIpForwardTable2(AF_UNSPEC, &mut routes).0 != 0 {
            return None;
        }
        let rows = std::slice::from_raw_parts((*routes).Table.as_ptr(), (*routes).NumEntries as usize);
        let mut routed: Vec<u64> = rows
            .iter()
            .filter(|r| r.DestinationPrefix.PrefixLength == 0 && !r.Loopback)
            .map(|r| r.InterfaceLuid.Value)
            .collect();
        routed.sort_unstable();
        routed.dedup();
        FreeMibTable(routes as _);

        let mut best_index = 0;
        GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut best_index);
        Some(Snapshot { ifaces, routed, best_index })
    }
}

impl Snapshot {
    /// The adapters whose bytes count as internet usage. A VPN's traffic also
    /// crosses the real adapter underneath, so virtual ones are only used when
    /// no physical adapter has a route (e.g. a bridged Hyper-V switch).
    pub fn internet(&self) -> Vec<&Iface> {
        let all: Vec<&Iface> =
            self.ifaces.iter().filter(|i| i.up && self.routed.contains(&i.luid)).collect();
        let real: Vec<&Iface> = all.iter().copied().filter(|i| i.physical).collect();
        if real.is_empty() { all } else { real }
    }

    pub fn primary(&self) -> Option<&Iface> {
        let c = self.internet();
        c.iter().find(|i| i.index == self.best_index).or(c.first()).copied()
    }
}

pub fn local_ip(luid: u64) -> Option<String> {
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetUnicastIpAddressTable(AF_INET, &mut table).0 != 0 {
            return None;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let ip = rows.iter().find(|r| r.InterfaceLuid.Value == luid).map(|r| {
            let b = r.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes();
            format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
        });
        FreeMibTable(table as _);
        ip
    }
}

pub type Counters = HashMap<u64, (u64, u64)>;

/// Converts ever-growing adapter counters into bytes used since the last look.
pub struct Tracker {
    pub last: Counters,
    started: bool,
}

impl Tracker {
    /// `last` holds the counters saved by the previous run, so traffic that
    /// happened while the app was closed is still counted.
    pub fn new(last: Counters) -> Self {
        Self { last, started: false }
    }

    pub fn step(&mut self, ifaces: &[Iface], counted: &[u64], elapsed: f64) -> (u64, u64) {
        let mut sum = (0, 0);
        for i in ifaces {
            let now = (i.down, i.up_bytes);
            let delta = match self.last.insert(i.luid, now) {
                Some(p) if now.0 >= p.0 && now.1 >= p.1 => (now.0 - p.0, now.1 - p.1),
                Some(_) => now, // counter restarted: reboot, or adapter re-plugged
                None if self.started => now,
                None => (0, 0),
            };
            // A driver that briefly reports nonsense must not add phantom gigabytes.
            let link = if i.link_bps == 0 || i.link_bps == u64::MAX { 10_000_000_000 } else { i.link_bps };
            let limit = (link as f64 / 8.0 * elapsed.max(1.0) * 4.0).max(50e6);
            let sane = !self.started || (delta.0 as f64 <= limit && delta.1 as f64 <= limit);
            if sane && counted.contains(&i.luid) {
                sum.0 += delta.0;
                sum.1 += delta.1;
            }
        }
        self.started = true;
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(luid: u64, down: u64, up: u64) -> Iface {
        Iface { luid, index: luid as u32, physical: true, up: true, link_bps: 1_000_000_000, down, up_bytes: up, ..Default::default() }
    }

    #[test]
    fn first_ever_look_is_a_baseline() {
        let mut t = Tracker::new(Counters::new());
        assert_eq!(t.step(&[iface(1, 5000, 700)], &[1], 1.0), (0, 0));
        assert_eq!(t.step(&[iface(1, 6000, 750)], &[1], 1.0), (1000, 50));
    }

    #[test]
    fn traffic_while_closed_and_after_reboot_is_counted() {
        let mut t = Tracker::new(Counters::from([(1, (1000, 100))]));
        assert_eq!(t.step(&[iface(1, 9000, 400)], &[1], 1.0), (8000, 300));
        let mut t = Tracker::new(Counters::from([(1, (9000, 400))]));
        assert_eq!(t.step(&[iface(1, 250, 20)], &[1], 1.0), (250, 20));
    }

    #[test]
    fn hotplug_glitches_and_uncounted_adapters() {
        let mut t = Tracker::new(Counters::new());
        t.step(&[iface(1, 100, 100)], &[1], 1.0);
        assert_eq!(t.step(&[iface(1, 100, 100), iface(2, 300, 30)], &[1, 2], 1.0), (300, 30));
        assert_eq!(t.step(&[iface(1, 900, 900), iface(2, 300, 30)], &[2], 1.0), (0, 0));
        assert_eq!(t.step(&[iface(1, 900_000_000_000, 900)], &[1], 1.0), (0, 0));
    }

    #[test]
    fn vpn_is_not_counted_twice() {
        let mut vpn = iface(9, 0, 0);
        vpn.physical = false;
        let mut s = Snapshot { ifaces: vec![iface(1, 0, 0), vpn], routed: vec![1, 9], best_index: 9 };
        assert_eq!(s.internet().iter().map(|i| i.luid).collect::<Vec<_>>(), [1]);
        s.routed = vec![9];
        assert_eq!(s.primary().unwrap().luid, 9);
    }

    #[test]
    #[ignore = "prints this PC's adapters"]
    fn live() {
        let s = snapshot().unwrap();
        for i in s.internet() {
            println!("counted: {i:?} ip={:?}", local_ip(i.luid));
        }
    }
}
