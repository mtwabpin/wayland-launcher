//! Mains or battery, straight from the kernel.
use crate::wake::Wake;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    /// Runs on the battery alone.
    pub discharging: bool,
    /// None without a battery.
    pub percent: Option<f32>,
}

/// `dir` is /sys/class/power_supply, or a copy of it in tests.
pub fn read(dir: &Path) -> Battery {
    let (mut mains, mut empties, mut now, mut full) = (false, false, 0.0, 0.0);
    for supply in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let get = |name: &str| std::fs::read_to_string(supply.path().join(name)).unwrap_or_default().trim().to_string();
        match get("type").as_str() {
            // A mouse or a headset has a battery too.
            "Battery" if get("scope") != "Device" => {
                empties |= get("status") == "Discharging";
                if let Ok(percent) = get("capacity").parse::<f32>() {
                    now += percent.clamp(0.0, 100.0);
                    full += 1.0;
                }
            }
            "Mains" | "USB" => mains |= get("online") == "1",
            _ => {}
        }
    }
    Battery { discharging: empties && !mains, percent: (full > 0.0).then(|| (now / full).round()) }
}

/// Tells the main loop now and after every change. On a thread, because some firmware takes long to answer.
pub fn watch(dir: PathBuf, tell: Sender<Battery>, wake: Wake) {
    let run = move || {
        let mut last = None;
        loop {
            let now = read(&dir);
            if last != Some(now) {
                last = Some(now);
                if tell.send(now).is_err() {
                    return;
                }
                wake.wake();
            }
            std::thread::sleep(EVERY);
        }
    };
    let _ = std::thread::Builder::new().name("battery".into()).spawn(run);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_laptops_have() {
        let dir = std::env::temp_dir().join(format!("supply-{}", std::process::id()));
        let put = |name: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            files.iter().for_each(|(f, v)| std::fs::write(dir.join(name).join(f), format!("{v}\n")).unwrap());
        };
        assert_eq!(read(&dir), Battery { discharging: false, percent: None });
        put("AC", &[("type", "Mains"), ("online", "1")]);
        put("mouse", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("capacity", "3")]);
        assert_eq!(read(&dir), Battery { discharging: false, percent: None });
        put("BAT0", &[("type", "Battery"), ("status", "Charging"), ("capacity", "80")]);
        put("BAT1", &[("type", "Battery"), ("status", "Unknown"), ("capacity", "41")]);
        assert_eq!(read(&dir), Battery { discharging: false, percent: Some(61.0) });
        // A weak charger: it drains although it is plugged in.
        put("BAT0", &[("status", "Discharging")]);
        assert!(!read(&dir).discharging);
        put("AC", &[("online", "0")]);
        assert!(read(&dir).discharging);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
