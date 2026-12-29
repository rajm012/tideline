//! Usage history and settings on disk: two small text files, replaced atomically.
use crate::{dates, net::Counters};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::*;

pub type Bytes = (u64, u64);

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub widget: bool,
    pub bits: bool,
    pub theme: String,
    pub main_pos: Option<(i32, i32)>,
    pub widget_pos: Option<(i32, i32)>,
    pub first_run: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { widget: true, bits: false, theme: "auto".into(), main_pos: None, widget_pos: None, first_run: true }
    }
}

pub struct Store {
    pub dir: PathBuf,
    pub days: BTreeMap<i32, Bytes>,
    pub settings: Settings,
}

const HEADER: &str = "date,download_bytes,upload_bytes";

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("TIDELINE_DATA") {
        return d.into();
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Tideline")
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    unsafe {
        MoveFileExW(
            &HSTRING::from(tmp.as_path()),
            &HSTRING::from(path),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(io::Error::other)
}

fn pair<T: std::str::FromStr>(s: &str) -> Option<(T, T)> {
    let (a, b) = s.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

impl Store {
    pub fn load(dir: PathBuf) -> (Self, Counters) {
        let _ = fs::create_dir_all(&dir);
        let mut s = Self { dir, days: BTreeMap::new(), settings: Settings::default() };
        let usage = s.dir.join("usage.csv");
        if let Ok(raw) = fs::read(&usage) {
            let mut damaged = false;
            for line in String::from_utf8_lossy(&raw).lines().skip(1).filter(|l| !l.trim().is_empty()) {
                let row = line.split_once(',').and_then(|(d, v)| Some((dates::parse_iso(d)?, pair::<u64>(v)?)));
                match row {
                    Some((d, v)) => {
                        s.days.insert(d, v);
                    }
                    None => damaged = true,
                }
            }
            if damaged {
                // Keep the original before the next save drops the unreadable rows.
                let _ = fs::copy(&usage, s.dir.join("usage-damaged.csv"));
            }
        }
        let mut counters = Counters::new();
        if let Ok(text) = fs::read_to_string(s.dir.join("state.txt")) {
            s.settings.first_run = false;
            for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
                match k {
                    "widget" => s.settings.widget = v == "1",
                    "bits" => s.settings.bits = v == "1",
                    "theme" => s.settings.theme = v.into(),
                    "main_pos" => s.settings.main_pos = pair(v),
                    "widget_pos" => s.settings.widget_pos = pair(v),
                    _ => {
                        if let (Some(id), Some(c)) =
                            (k.strip_prefix("adapter.").and_then(|i| i.parse().ok()), pair(v))
                        {
                            counters.insert(id, c);
                        }
                    }
                }
            }
        }
        (s, counters)
    }

    pub fn add(&mut self, day: i32, b: Bytes) {
        if b != (0, 0) {
            let e = self.days.entry(day).or_default();
            e.0 += b.0;
            e.1 += b.1;
        }
    }

    pub fn day(&self, day: i32) -> Bytes {
        self.days.get(&day).copied().unwrap_or_default()
    }

    pub fn total(&self) -> Bytes {
        self.days.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    }

    pub fn month(&self, today: i32) -> Bytes {
        let first = today - dates::to_ymd(today).2 as i32 + 1;
        self.days.range(first..=today).fold((0, 0), |a, (_, b)| (a.0 + b.0, a.1 + b.1))
    }

    pub fn save(&self, counters: &Counters) -> io::Result<()> {
        let mut csv = format!("{HEADER}\n");
        for (d, (down, up)) in &self.days {
            csv += &format!("{},{down},{up}\n", dates::iso(*d));
        }
        write_atomic(&self.dir.join("usage.csv"), &csv)?;
        // Counters go second and only if usage was saved: if Excel holds the
        // CSV open, the unsaved bytes are picked up again from the counters.
        let s = &self.settings;
        let mut t = format!("widget={}\nbits={}\ntheme={}\n", s.widget as u8, s.bits as u8, s.theme);
        for (k, p) in [("main_pos", s.main_pos), ("widget_pos", s.widget_pos)] {
            if let Some((x, y)) = p {
                t += &format!("{k}={x},{y}\n");
            }
        }
        for (id, (d, u)) in counters {
            t += &format!("adapter.{id}={d},{u}\n");
        }
        write_atomic(&self.dir.join("state.txt"), &t)
    }
}

/// 1 KB = 1024 bytes, the same as Windows' own data usage page.
pub fn size(bytes: u64) -> (String, &'static str) {
    scaled(bytes as f64 / 1024.0, 1024.0, &["KB", "MB", "GB", "TB"])
}

pub fn speed(bytes_per_s: f64, bits: bool) -> (String, &'static str) {
    if bits {
        scaled(bytes_per_s * 8.0 / 1000.0, 1000.0, &["Kbps", "Mbps", "Gbps"])
    } else {
        scaled(bytes_per_s / 1024.0, 1024.0, &["KB/s", "MB/s", "GB/s"])
    }
}

fn scaled(mut v: f64, step: f64, units: &[&'static str]) -> (String, &'static str) {
    let mut i = 0;
    while v >= 999.5 && i + 1 < units.len() {
        v /= step;
        i += 1;
    }
    let n = if v < 0.05 {
        "0".into()
    } else if i == 0 && v >= 10.0 || v >= 99.95 {
        format!("{v:.0}")
    } else if i == 0 || v >= 9.995 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    (n, units[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_reloads() {
        let dir = std::env::temp_dir().join(format!("tideline-test-{}", std::process::id()));
        let (mut s, c) = Store::load(dir.clone());
        assert!(s.settings.first_run && c.is_empty());
        let d = dates::from_ymd(2026, 12, 1);
        s.add(d - 1, (10, 1));
        s.add(d, (20, 2));
        s.add(d, (5, 0));
        s.add(d + 3, (100, 7));
        s.settings.widget_pos = Some((-5, 9));
        let counters = Counters::from([(77, (123, 456))]);
        s.save(&counters).unwrap();
        s.save(&counters).unwrap();
        let (r, c) = Store::load(dir.clone());
        assert_eq!((r.days.clone(), c), (s.days.clone(), counters));
        assert_eq!(r.settings.widget_pos, Some((-5, 9)));
        assert_eq!(r.day(d), (25, 2));
        assert_eq!(r.month(d + 5), (125, 9));
        assert_eq!(r.total(), (135, 10));

        fs::write(dir.join("usage.csv"), format!("{HEADER}\n2026-12-01,5,6\ngarbage\n")).unwrap();
        let (r, _) = Store::load(dir.clone());
        assert_eq!(r.total(), (5, 6));
        assert!(dir.join("usage-damaged.csv").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn readable_units() {
        let f = |b| { let (n, u) = size(b); format!("{n} {u}") };
        assert_eq!(f(0), "0 KB");
        assert_eq!(f(1536), "1.5 KB");
        assert_eq!(f(1023 * 1024), "1.00 MB");
        assert_eq!(f(13_314_398_618), "12.4 GB");
        assert_eq!(speed(12_500_000.0, true), ("100".into(), "Mbps"));
    }
}
