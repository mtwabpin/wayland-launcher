//! What a plugin may do belongs to this one plugin, and to what the user has seen.
mod common;
use common::{Launcher, folder, worker};
use launcher_plugins::{Http, Options, Plugins};
use std::path::Path;
use std::time::Duration;

/// The most memory this program has used so far, in MB.
fn peak() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap() >> 10
}

/// plugin.toml can be something else than a small file. The launcher starts anyway, at once and without reading it whole.
#[test]
fn a_manifest_that_is_no_small_file() {
    let dir = folder();
    let starts = |dir: &Path| {
        let home = dir.join("launcher");
        let options = Options { folder: home.join("plugins"), shipped: None, database: None, own: vec![home], worker: worker(), http: Http::default(), work: Duration::from_secs(5) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(Plugins::new(options).is_ok()));
        rx.recv_timeout(Duration::from_secs(5))
    };
    let at = |id: &str| {
        let folder = dir.join("launcher/plugins").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("plugin.toml")
    };
    let before = peak();
    // It has a size and takes no room on the disk.
    std::fs::File::create(at("big")).unwrap().set_len(200 << 20).unwrap();
    std::fs::create_dir(at("folder")).unwrap();
    std::fs::write(dir.join("elsewhere"), "id = 'link'").unwrap();
    std::os::unix::fs::symlink(dir.join("elsewhere"), at("link")).unwrap();
    assert_eq!(starts(&dir), Ok(true));
    assert!(peak() < before + 100, "{} MB more", peak() - before);
    let pipe = std::ffi::CString::new(at("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert_eq!(starts(&dir), Ok(true));

    let l = Launcher::new(dir.clone(), Http::default());
    let list = l.text("plugin");
    assert_eq!(list.matches("broken").count(), 4, "{list}");
    for id in ["big", "folder", "link", "pipe"] {
        std::fs::rename(dir.join("launcher/plugins").join(id), dir.join(id)).unwrap();
        l.text("plugin reload");
        l.error(&format!("plugin add {}", dir.join(id).display()));
    }
    assert!(peak() < before + 100);
}
