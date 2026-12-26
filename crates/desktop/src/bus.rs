//! The two message buses.
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;
use zbus::connection::Builder;
use zbus::proxy::CacheProperties;
use zbus::{Connection, DynamicType, OwnedVariant, Type, Variant, fdo};

#[derive(Clone, Debug)]
pub struct Buses {
    /// None when there is no such bus.
    pub session: Option<String>,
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
        let session = set("DBUS_SESSION_BUS_ADDRESS")
            .or_else(|| set("XDG_RUNTIME_DIR").map(|dir| format!("unix:path={dir}/bus")))
            .filter(|a| exists(a));
        let usual = || session.is_some().then(|| "unix:path=/run/dbus/system_bus_socket".to_string());
        Buses { system: set("DBUS_SYSTEM_BUS_ADDRESS").or_else(usual), session, patience: Duration::from_secs(5) }
    }

    /// Connects to the session bus, does something there and waits for the end. Not from inside another one.
    pub fn on_session<T>(&self, work: impl AsyncFnOnce(Bus) -> zbus::Result<T>) -> zbus::Result<T> {
        self.on(&self.session, work)
    }

    pub fn on_system<T>(&self, work: impl AsyncFnOnce(Bus) -> zbus::Result<T>) -> zbus::Result<T> {
        self.on(&self.system, work)
    }

    fn on<T>(&self, address: &Option<String>, work: impl AsyncFnOnce(Bus) -> zbus::Result<T>) -> zbus::Result<T> {
        let address = address.as_deref().ok_or_else(|| zbus::Error::Address("there is none".into()))?;
        zbus::block_on(async { work(Bus(Builder::address(address).method_timeout(self.patience).build().await?)).await })
    }
}

/// A connection. Services are named by their name, path and interface.
pub struct Bus(Connection);
pub type Place<'a> = (&'a str, &'a str, &'a str);

impl Bus {
    pub async fn call<B: Serialize + DynamicType, R: DeserializeOwned + Type>(
        &self,
        at: Place<'_>,
        method: &str,
        body: &B,
    ) -> zbus::Result<R> {
        self.0.call_method(Some(at.0), at.1, Some(at.2), method, body).await?.body().deserialize()
    }
    /// All properties of an interface.
    pub async fn properties(&self, (service, path, interface): Place<'_>) -> zbus::Result<Properties> {
        self.call((service, path, "org.freedesktop.DBus.Properties"), "GetAll", &interface).await.map(Properties)
    }
    pub async fn set(&self, (service, path, interface): Place<'_>, name: &str, value: Variant<'_>) -> zbus::Result<()> {
        self.call((service, path, "org.freedesktop.DBus.Properties"), "Set", &(interface, name, value)).await
    }
    /// To hear of what changes there.
    pub async fn proxy(&self, (service, path, interface): Place<'static>) -> zbus::Result<zbus::Proxy<'static>> {
        let proxy = zbus::proxy::Builder::new(&self.0).destination(service).path(path).interface(interface);
        proxy.cache_properties(CacheProperties::No).build().await
    }
    pub async fn names(&self) -> zbus::Result<Vec<String>> {
        self.call(("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"), "ListNames", &()).await
    }
}

#[derive(Debug, Default)]
pub struct Properties(pub HashMap<String, OwnedVariant>);

impl Properties {
    /// None when it is missing or something else than expected.
    pub fn get<T: TryFrom<OwnedVariant>>(&self, name: &str) -> Option<T> {
        self.0.get(name)?.try_clone().ok()?.try_into().ok()
    }
    /// Not every program sends the type that the specification wants.
    pub fn number(&self, name: &str) -> Option<f64> {
        let small = || self.get::<i32>(name).map(f64::from).or_else(|| self.get::<u32>(name).map(f64::from));
        let large = || self.get::<i64>(name).map(|n| n as f64).or_else(|| self.get::<u64>(name).map(|n| n as f64));
        self.get::<f64>(name).or_else(large).or_else(small).filter(|n| n.is_finite())
    }
}

/// What went wrong, in words for the user. `who`: "Bluetooth", "The player".
pub fn explain(who: &str, error: &zbus::Error) -> String {
    let late = |e: &std::io::Error| e.kind() == ErrorKind::TimedOut;
    match error {
        zbus::Error::Address(_) | zbus::Error::Connection(..) | zbus::Error::Handshake(_) => {
            format!("{who} can't be reached: there is no message bus")
        }
        zbus::Error::InputOutput(e) if late(e) => format!("{who} doesn't answer"),
        zbus::Error::FDO(e) => match &**e {
            fdo::Error::ServiceUnknown(_) | fdo::Error::NameHasNoOwner(_) | fdo::Error::UnknownObject(_) => {
                format!("{who} isn't available on this computer")
            }
            fdo::Error::NoReply(_) | fdo::Error::TimedOut(_) | fdo::Error::Timeout(_) => format!("{who} doesn't answer"),
            fdo::Error::AccessDenied(_) | fdo::Error::InteractiveAuthorizationRequired(_) => format!("{who} doesn't allow this"),
            fdo::Error::UnknownMethod(_) | fdo::Error::UnknownInterface(_) | fdo::Error::UnknownProperty(_) => {
                format!("{who} can't do this here")
            }
            other => format!("{who} refused: {}", plain(&other.to_string())),
        },
        zbus::Error::MethodError(_, Some(text), _) => format!("{who} refused: {}", plain(text)),
        other => format!("{who}: {}", plain(&other.to_string())),
    }
}

/// Without the name of the error in front: "org.freedesktop.login1.OperationInProgress: There's already ...".
fn plain(text: &str) -> &str {
    text.split_once(": ").filter(|(name, _)| name.contains('.') && !name.contains(' ')).map_or(text, |(_, rest)| rest)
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
