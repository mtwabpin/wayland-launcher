//! The two message buses.
use std::path::Path;
use std::time::Duration;
use zbus::Connection;
use zbus::connection::Builder;

#[derive(Clone, Debug)]
pub struct Buses {
    /// None when there is no such bus.
    pub session: Option<String>,
    #[allow(dead_code, reason = "the commands for session and system come next")]
    pub system: Option<String>,
    /// How long to wait for an answer.
    pub patience: Duration,
}

impl Buses {
    /// Those of the session the launcher runs in, from the environment.
    #[cfg(not(test))]
    pub fn current() -> Buses {
        Buses::from(|name| std::env::var(name).ok())
    }
    /// None at all: a test that forgets to bring its own must not find the user's.
    #[cfg(test)]
    pub fn current() -> Buses {
        Buses::from(|_| None)
    }

    /// The system bus has a usual place, and whoever talks to it can switch the computer off. So that place only counts beside a session
    /// bus that exists: a launcher in a test, with a runtime folder of its own, finds nothing instead of the computer's bus.
    fn from(env: impl Fn(&str) -> Option<String>) -> Buses {
        let set = |name: &str| env(name).filter(|v| !v.is_empty());
        let session = set("DBUS_SESSION_BUS_ADDRESS").or_else(|| set("XDG_RUNTIME_DIR").map(|dir| format!("unix:path={dir}/bus"))).filter(|a| exists(a));
        let usual = || session.is_some().then(|| "unix:path=/run/dbus/system_bus_socket".to_string());
        Buses { system: set("DBUS_SYSTEM_BUS_ADDRESS").or_else(usual), session, patience: Duration::from_secs(5) }
    }

    /// Connects to the session bus, does something there and waits for the end. Not from inside another `on_session`.
    pub fn on_session<T>(&self, work: impl AsyncFnOnce(Connection) -> zbus::Result<T>) -> zbus::Result<T> {
        let address = self.session.as_deref().ok_or_else(|| zbus::Error::Address("there is no session bus".into()))?;
        zbus::block_on(async { work(Builder::address(address).method_timeout(self.patience).build().await?).await })
    }
}

/// False for a socket file that isn't there. Other kinds of addresses show it only when somebody connects.
fn exists(address: &str) -> bool {
    let path = address.strip_prefix("unix:path=").map(|rest| rest.split([',', ';']).next().unwrap_or(rest));
    path.is_none_or(|p| Path::new(p).exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestBus;

    #[test]
    fn never_finds_the_computers_bus_by_accident() {
        let found = |all: &[(&str, &str)]| {
            let b = Buses::from(|name| all.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()));
            (b.session, b.system)
        };
        assert_eq!(found(&[]), (None, None));
        let empty = std::env::temp_dir();
        assert_eq!(found(&[("XDG_RUNTIME_DIR", empty.join("none").to_str().unwrap())]), (None, None));
        assert_eq!(found(&[("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere/bus,guid=1"), ("XDG_RUNTIME_DIR", "/nowhere")]), (None, None));
        assert_eq!(found(&[("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nowhere/a")]), (None, Some("unix:path=/nowhere/a".into())));

        let bus = TestBus::start();
        let address = bus.buses().session.unwrap();
        let (session, system) = found(&[("DBUS_SESSION_BUS_ADDRESS", &address)]);
        assert_eq!((session.unwrap(), system.unwrap().as_str()), (address, "unix:path=/run/dbus/system_bus_socket"));
    }
}
