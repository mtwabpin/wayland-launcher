//! Gives a started program a systemd scope of its own, as GNOME and KDE do. Without it, the program would count as part of the launcher's service:
//! stopping or updating the launcher would end every app opened with it. Where there is no systemd for the user, nothing happens.
use crate::env::Env;
use std::fs;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Starting an app never waits longer than this for systemd.
const PATIENCE: Duration = Duration::from_millis(1500);

/// Moves the process, which hasn't started the program yet, into a new scope. False: it stays where it is.
pub fn place(env: &Env, id: &str, pid: i32) -> bool {
    let Ok(busctl) = crate::exec::find("busctl", &env.dirs("PATH", "")) else { return false };
    let name = name(id, pid);
    let deadline = Instant::now() + PATIENCE;
    let child = Command::new(busctl)
        .args(["--user", "--auto-start=no", "--timeout=1", "--quiet", "call"])
        .args(["org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartTransientUnit"])
        .args(["ssa(sv)a(sa(sv))", &name, "fail", "3"])
        .args(["PIDs", "au", "1", &pid.to_string()])
        .args(["Slice", "s", "app.slice"])
        .args(["CollectMode", "s", "inactive-or-failed", "0"])
        .env_clear()
        .envs(env.0.iter().map(|(n, v)| (n, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let accepted = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => sleep(Duration::from_millis(1)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // systemd has only promised it. Processes that the program starts before the move would stay with the launcher.
    let moved = || fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|c| c.trim_end().ends_with(&name));
    while accepted && Instant::now() < deadline {
        if moved() {
            return true;
        }
        sleep(Duration::from_millis(1));
    }
    false
}

/// "app-launcher-org.example.App-1234.scope", the form systemd recommends to desktops. Odd characters become \x2d and the like.
fn name(id: &str, pid: i32) -> String {
    let mut escaped = String::new();
    for (i, b) in id.strip_suffix(".desktop").unwrap_or(id).bytes().enumerate() {
        if b.is_ascii_alphanumeric() || b == b'_' || (b == b'.' && i > 0) {
            escaped.push(b as char);
        } else {
            escaped += &format!("\\x{b:02x}");
        }
        if escaped.len() > 150 {
            break; // systemd takes 255 characters for the whole name.
        }
    }
    format!("app-{}-{escaped}-{pid}.scope", launcher_core::NAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn names_are_safe() {
        assert_eq!(name("org.example.App.desktop", 7), "app-launcher-org.example.App-7.scope");
        assert_eq!(name(".a-b/ü\n.desktop", 7), r"app-launcher-\x2ea\x2db\x2f\xc3\xbc\x0a-7.scope");
        assert!(name(&"ü".repeat(400), i32::MAX).len() < 200);
    }

    #[test]
    fn asks_systemd_and_gives_up_in_time() {
        let t = Folder::new("scope");
        let env = Env(vec![("PATH".into(), t.path("bin").into()), ("OUT".into(), t.path("out").into())]);
        let me = std::process::id() as i32;
        assert!(!place(&env, "a.desktop", me)); // No systemd here.
        let sh = fs::canonicalize("/bin/sh").unwrap().display().to_string();
        t.script("bin/busctl", &format!("#!{sh}\nprintf '%s\\n' \"$@\" > \"$OUT\"; exit 1\n"));
        let start = Instant::now();
        assert!(!place(&env, "a.desktop", me)); // It says no.
        assert!(start.elapsed() < PATIENCE);
        let asked = fs::read_to_string(t.path("out")).unwrap();
        let unit = name("a.desktop", me);
        assert!(asked.ends_with(&format!("StartTransientUnit\nssa(sv)a(sa(sv))\n{unit}\nfail\n3\nPIDs\nau\n1\n{me}\nSlice\ns\napp.slice\nCollectMode\ns\ninactive-or-failed\n0\n")), "{asked}");
        for never in ["exit 0", "while :; do :; done"] {
            t.script("bin/busctl", &format!("#!{sh}\n{never}\n"));
            let start = Instant::now();
            assert!(!place(&env, "a.desktop", me)); // It says yes and does nothing, or it hangs.
            assert!(start.elapsed() < PATIENCE * 2);
        }
    }
}
