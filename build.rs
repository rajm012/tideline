//! Draws the app icon (a wave above and below a waterline) and embeds it in the exe.
use std::{env, fs, path::Path, process::Command};

fn pixel(u: f32, v: f32) -> [f32; 4] {
    // Rounded square, coordinates 0..1
    let r = 0.23;
    let (dx, dy) = (((u - 0.5).abs() - (0.5 - r)).max(0.0), ((v - 0.5).abs() - (0.5 - r)).max(0.0));
    if (dx * dx + dy * dy).sqrt() > r {
        return [0.0; 4];
    }
    let line = 0.60;
    let bump = |c: f32, w: f32| (-((u - c) / w).powi(2)).exp();
    let crest = line - 0.40 * bump(0.40, 0.17) - 0.17 * bump(0.76, 0.12);
    let trough = line + 0.22 * bump(0.58, 0.18);
    let c = if (v - line).abs() < 0.022 {
        [234.0, 243.0, 245.0]
    } else if v < line && v > crest {
        [63.0, 176.0, 214.0]
    } else if v > line && v < trough {
        [232.0, 128.0, 84.0]
    } else {
        [22.0, 42.0, 52.0]
    };
    [c[0], c[1], c[2], 255.0]
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let sizes = [16usize, 20, 24, 32, 48, 64, 256];
    let mut images = Vec::new();
    for &n in &sizes {
        let mut img: Vec<u8> = Vec::new();
        for v in [40u32, n as u32, 2 * n as u32, 1 | (32 << 16), 0, 0, 0, 0, 0, 0] {
            img.extend(v.to_le_bytes());
        }
        const S: usize = 6;
        for y in (0..n).rev() {
            for x in 0..n {
                let mut acc = [0f32; 4];
                for i in 0..S * S {
                    let u = (x as f32 + ((i % S) as f32 + 0.5) / S as f32) / n as f32;
                    let v = (y as f32 + ((i / S) as f32 + 0.5) / S as f32) / n as f32;
                    let p = pixel(u, v);
                    let hit = p[3] / 255.0;
                    for k in 0..3 {
                        acc[k] += p[k] * hit;
                    }
                    acc[3] += hit;
                }
                let a = acc[3].max(1e-6);
                img.extend([
                    (acc[2] / a) as u8,
                    (acc[1] / a) as u8,
                    (acc[0] / a) as u8,
                    (acc[3] / (S * S) as f32 * 255.0) as u8,
                ]);
            }
        }
        img.extend(std::iter::repeat(0u8).take(n.div_ceil(32) * 4 * n));
        images.push(img);
    }
    let mut ico: Vec<u8> = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len();
    for (n, img) in sizes.iter().zip(&images) {
        ico.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]); // 256 wraps to 0, as the format wants
        ico.extend((img.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        offset += img.len();
    }
    images.iter().for_each(|i| ico.extend(i));
    let out = env::var("OUT_DIR").unwrap();
    let dir = Path::new(&out);
    fs::write(dir.join("tideline.ico"), ico).unwrap();
    fs::write(dir.join("app.rc"), RC).unwrap();
    // Relative names, because windres cannot cope with spaces in paths.
    let run = Command::new("windres").args(["app.rc", "-O", "coff", "-o", "app.o"]).current_dir(dir).status();
    if matches!(run, Ok(s) if s.success()) {
        println!("cargo:rustc-link-arg-bins={}", dir.join("app.o").display());
    } else {
        println!("cargo:warning=windres not available: building without the app icon ({run:?})");
    }
}

const RC: &str = r#"
1 ICON "tideline.ico"
1 VERSIONINFO
FILEVERSION 0,1,0,0
PRODUCTVERSION 0,1,0,0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "ProductName", "Tideline"
      VALUE "FileDescription", "Tideline"
      VALUE "FileVersion", "0.1.0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 0x04B0
  END
END
"#;
