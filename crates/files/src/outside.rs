//! What happens outside the launcher: an app opens a file, the file manager shows it, a terminal starts.
use std::path::Path;
use std::time::Duration;
use zbus::connection::Builder;
use zbus::fdo;

const SERVICE: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";
/// For an answer. A file manager that has to start first may need longer, but by then it is on its way.
const PATIENCE: Duration = Duration::from_secs(5);

/// Tests have their own, so that nothing opens on the user's desktop.
pub trait Outside: Send + Sync {
    /// `terminal` is the setting.
    fn open(&self, path: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String>;
    fn terminal(&self, folder: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String>;
    /// Shows the file in its folder. False when there is no file manager that can do that.
    fn show(&self, address: &str, token: Option<&str>) -> bool;
}

pub struct Desktop;

impl Outside for Desktop {
    fn open(&self, path: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
        launcher_apps::open_file(path, terminal, token)
    }
    fn terminal(&self, folder: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
        launcher_apps::open_terminal(folder, terminal, token)
    }
    fn show(&self, address: &str, token: Option<&str>) -> bool {
        let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let bus = set("DBUS_SESSION_BUS_ADDRESS").or_else(|| set("XDG_RUNTIME_DIR").map(|dir| format!("unix:path={dir}/bus")));
        bus.is_some_and(|bus| show(&bus, address, token, PATIENCE))
    }
}

pub fn show(bus: &str, address: &str, token: Option<&str>, patience: Duration) -> bool {
    let result = zbus::block_on(async {
        let bus = Builder::address(bus).method_timeout(patience).build().await?;
        bus.call_method(Some(SERVICE), PATH, Some(SERVICE), "ShowItems", &(vec![address], token.unwrap_or_default())).await.map(drop)
    });
    match result {
        Ok(()) => true,
        // It is there, only slow. Another window for the same folder would be one too many.
        Err(zbus::Error::InputOutput(e)) => e.kind() == std::io::ErrorKind::TimedOut,
        Err(zbus::Error::FDO(e)) => matches!(*e, fdo::Error::NoReply(_) | fdo::Error::TimedOut(_) | fdo::Error::Timeout(_)),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestBus;
    use std::sync::mpsc::{Sender, channel};

    struct Manager(Sender<(Vec<String>, String)>, bool);

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl Manager {
        async fn show_items(&self, items: Vec<String>, token: String) {
            self.0.send((items, token)).unwrap();
            if self.1 {
                std::future::pending::<()>().await;
            }
        }
    }

    #[test]
    fn a_pretended_file_manager() {
        for hangs in [false, true] {
            let bus = TestBus::start(&format!("bus-{hangs}"));
            let show = |token| show(&bus.address, "file:///a%20b", token, Duration::from_millis(500));
            assert!(!show(None), "nobody is there");
            let (tell, told) = channel();
            let manager = Builder::address(bus.address.as_str()).name(SERVICE).serve_at(PATH, Manager(tell, hangs));
            let _manager = zbus::block_on(manager.build()).unwrap();
            assert!(show(Some("token")), "one that hangs is opening something: {hangs}");
            assert_eq!(told.recv().unwrap(), (vec!["file:///a%20b".to_string()], "token".to_string()));
        }
        assert!(!show("unix:path=/nowhere/bus", "file:///a", None, PATIENCE));
    }
}
