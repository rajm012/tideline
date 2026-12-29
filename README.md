# Tideline

A small internet monitor for Windows, written in Rust. Downloads rise above the waterline, uploads hang below it.

- Live download and upload speed, in MB/s or Mbps
- Data used today, this month and in total, with a 30-day chart
- Network name, IP address, signal, ping, link speed, peak speed
- A floating widget that stays on top: drag to move, click to open, right-click for the menu
- Tray icon, and a "Start with Windows" switch

## Install

The exe is not in this repository. [Build it](#build) first, then copy it next to the installer and run that:

    copy target\release\tideline.exe .
    powershell -ExecutionPolicy Bypass -File .\install.ps1

Add `-Uninstall` to remove it. Your usage history is kept.

## What is counted

Tideline reads Windows' own byte counters once a second for every physical adapter that has a route to the internet: Wi-Fi, Ethernet, USB tethering. VPN traffic is counted once.

- Traffic to other devices on your local network, over the same adapter, is included. The counters cannot tell it apart.
- Traffic while Tideline is closed is added at the next start, as far as the adapter's counter still holds it. It is booked to the day of that start.
- On first launch the history is filled from Windows' own records (up to 60 days), so the total can start before you installed Tideline.
- 1 GB is 1024 MB, as on Windows' data usage page. Mbps uses 1000.

Ping goes to 1.1.1.1 every 5 seconds, only while the dashboard is open. Nothing else is sent.

## Files

`%LOCALAPPDATA%\Tideline\usage.csv` holds one row per day (date, bytes down, bytes up). `state.txt` beside it holds settings and counters; set `theme=light` or `theme=dark` there, with Tideline closed, to override the Windows theme.

## Build

Needs Rust with the `x86_64-pc-windows-gnu` toolchain, plus `windres` on PATH for the icon (Strawberry Perl and MSYS2 include it).

    cargo test
    cargo build --release

If the project's path is very long, set `CARGO_TARGET_DIR` to a short folder.
