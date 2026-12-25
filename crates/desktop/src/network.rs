//! Wi-Fi and VPN through NetworkManager, Bluetooth through BlueZ. Only what the computer already knows: new networks and devices need a
//! password or a pairing, and the settings of the desktop do that better.
use crate::bus::{Bus, Buses, Place, Properties, explain};
use crate::controls::{Group, called, row};
use launcher_core::entry::{Line, clean};
use launcher_core::{Block, Call, Output};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zbus::{OwnedObjectPath, OwnedVariant};

const NM: &str = "org.freedesktop.NetworkManager";
const MANAGER: Place = (NM, "/org/freedesktop/NetworkManager", NM);
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const SETTINGS: Place = (NM, "/org/freedesktop/NetworkManager/Settings", "org.freedesktop.NetworkManager.Settings");
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const BLUEZ: &str = "org.bluez";

/// How long a connection may take until we stop watching it.
const PATIENCE: Duration = Duration::from_secs(40);

type Sections = HashMap<String, HashMap<String, OwnedVariant>>;

pub struct Network {
    buses: Buses,
}

/// A network, VPN or Bluetooth device that the computer knows.
struct Known {
    name: String,
    path: OwnedObjectPath,
    /// The Wi-Fi card that can use it, or the Bluetooth adapter.
    device: OwnedObjectPath,
    connected: bool,
    /// Signal or battery, in percent.
    level: Option<u8>,
}

fn nowhere() -> OwnedObjectPath {
    OwnedObjectPath::try_from("/").expect("a path")
}

/// The name and the kind of a connection, and the name its network sends out.
fn settings(sections: &Sections) -> Option<(String, String, Vec<u8>)> {
    let get = |section: &str, name: &str| sections.get(section)?.get(name)?.try_clone().ok();
    let text = |name: &str| String::try_from(get("connection", name)?).ok();
    let ssid = get("802-11-wireless", "ssid").and_then(|v| Vec::<u8>::try_from(v).ok()).unwrap_or_default();
    Some((clean(&text("id")?), text("type")?, ssid))
}

async fn wifi_cards(bus: &Bus) -> zbus::Result<Vec<(OwnedObjectPath, Properties)>> {
    let all: Vec<OwnedObjectPath> = bus.call(MANAGER, "GetDevices", &()).await?;
    let mut cards = vec![];
    for path in all {
        // One may just have been unplugged.
        let Ok(device) = bus.properties((NM, path.as_str(), DEVICE)).await else { continue };
        if device.get::<u32>("DeviceType") == Some(2) {
            cards.push((path, device));
        }
    }
    Ok(cards)
}

/// The connections that are up or coming up, with their own path.
async fn active(bus: &Bus) -> zbus::Result<HashMap<OwnedObjectPath, OwnedObjectPath>> {
    let paths: Vec<OwnedObjectPath> = bus.properties(MANAGER).await?.get("ActiveConnections").unwrap_or_default();
    let mut all = HashMap::new();
    for path in paths {
        let Ok(properties) = bus.properties((NM, path.as_str(), ACTIVE)).await else { continue };
        if let (Some(connection), Some(1 | 2)) = (properties.get("Connection"), properties.get::<u32>("State")) {
            all.insert(connection, path);
        }
    }
    Ok(all)
}

/// The known networks that can be reached now.
async fn networks(bus: &Bus, cards: Vec<(OwnedObjectPath, Properties)>) -> zbus::Result<Vec<Known>> {
    let active = active(bus).await?;
    let mut known = vec![];
    for (device, properties) in cards {
        let mut strengths: HashMap<Vec<u8>, u8> = HashMap::new();
        let points: Vec<OwnedObjectPath> = bus.call((NM, device.as_str(), WIRELESS), "GetAllAccessPoints", &()).await.unwrap_or_default();
        for point in points {
            let Ok(point) = bus.properties((NM, point.as_str(), ACCESS_POINT)).await else { continue };
            let best = strengths.entry(point.get("Ssid").unwrap_or_default()).or_default();
            *best = point.get("Strength").unwrap_or(0).max(*best);
        }
        for path in properties.get::<Vec<OwnedObjectPath>>("AvailableConnections").unwrap_or_default() {
            let Ok(sections) = bus.call::<_, Sections>((NM, path.as_str(), CONNECTION), "GetSettings", &()).await else { continue };
            let Some((name, _, ssid)) = settings(&sections) else { continue };
            let connected = active.contains_key(&path);
            known.push(Known { name, connected, path, device: device.clone(), level: strengths.get(&ssid).copied() });
        }
    }
    Ok(known)
}

async fn vpns(bus: &Bus) -> zbus::Result<Vec<Known>> {
    let active = active(bus).await?;
    let paths: Vec<OwnedObjectPath> = bus.call(SETTINGS, "ListConnections", &()).await?;
    let mut known = vec![];
    for path in paths {
        let Ok(sections) = bus.call::<_, Sections>((NM, path.as_str(), CONNECTION), "GetSettings", &()).await else { continue };
        if let Some((name, kind, _)) = settings(&sections)
            && matches!(kind.as_str(), "vpn" | "wireguard")
        {
            known.push(Known { name, connected: active.contains_key(&path), path, device: nowhere(), level: None });
        }
    }
    Ok(known)
}

/// The adapters, and the paired devices of those that are on.
async fn bluetooth(bus: &Bus) -> zbus::Result<(Vec<(OwnedObjectPath, bool)>, Vec<Known>)> {
    let objects: HashMap<OwnedObjectPath, Sections> =
        bus.call((BLUEZ, "/", "org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).await?;
    let (mut adapters, mut known) = (vec![], vec![]);
    for (path, mut interfaces) in objects {
        if let Some(adapter) = interfaces.remove("org.bluez.Adapter1") {
            adapters.push((path, Properties(adapter).get("Powered") == Some(true)));
        } else if let Some(device) = interfaces.remove("org.bluez.Device1").map(Properties)
            && device.get("Paired") == Some(true)
        {
            let battery = interfaces.remove("org.bluez.Battery1").and_then(|b| Properties(b).get("Percentage"));
            let name = device.get("Alias").or_else(|| device.get("Address")).unwrap_or_else(|| "A device".to_string());
            let connected = device.get("Connected") == Some(true);
            known.push(Known {
                name: clean(&name),
                path,
                device: device.get("Adapter").unwrap_or_else(nowhere),
                connected,
                level: battery,
            });
        }
    }
    known.retain(|d| adapters.iter().any(|(path, on)| *on && *path == d.device));
    Ok((adapters, known))
}

/// Those in use first, then the strongest.
fn list(command: &str, mut known: Vec<Known>, what: &str, out: &Output) {
    known.sort_by(|a, b| {
        (!a.connected, u8::MAX - a.level.unwrap_or(0), &a.name).cmp(&(!b.connected, u8::MAX - b.level.unwrap_or(0), &b.name))
    });
    let about = |k: &Known| {
        let level = k.level.map(|n| format!("{what} {n} %"));
        let about = [k.connected.then(|| "connected".to_string()), level].into_iter().flatten().collect::<Vec<_>>().join(", ");
        if about.is_empty() { "not connected".into() } else { about }
    };
    out.block(Block::List(known.iter().map(|k| row(command, &k.name, about(k))).collect()));
}

impl Network {
    pub fn new(buses: &Buses) -> Network {
        Network { buses: buses.clone() }
    }

    fn ask<T>(&self, work: impl AsyncFnOnce(Bus) -> zbus::Result<T>) -> Result<T, String> {
        self.buses.on_system(work).map_err(|e| explain("NetworkManager", &e))
    }

    fn wifi(&self, text: &str, out: &Output) -> Result<(), String> {
        let (cards, manager) = self.ask(async |bus| Ok((wifi_cards(&bus).await?, bus.properties(MANAGER).await?)))?;
        if cards.is_empty() {
            return Err("This computer has no Wi-Fi".into());
        }
        let on = manager.get("WirelessEnabled") == Some(true);
        if manager.get("WirelessHardwareEnabled") == Some(false) {
            return Err("Wi-Fi is switched off by a key or a switch on the computer".into());
        }
        if let "on" | "off" = text {
            self.ask(async |bus| bus.set(MANAGER, "WirelessEnabled", (text == "on").into()).await)?;
            out.text(&format!("Wi-Fi is {text}"));
            return Ok(());
        }
        if !on {
            return Err("Wi-Fi is off. “wifi on” switches it on".into());
        }
        let known = self.ask(async |bus| networks(&bus, cards).await)?;
        if text.is_empty() {
            if known.is_empty() {
                out.text("No network that this computer knows is in reach");
            } else {
                list("wifi", known, "signal", out);
            }
            return Ok(());
        }
        let network = called(&known, |k| &k.name, text).ok_or_else(|| {
            format!("No known network in reach is called “{text}”. A new one needs its password first: add it in the network settings")
        })?;
        if network.connected {
            out.text(&format!("Already connected to {}", network.name));
            return Ok(());
        }
        self.connect(network, out)
    }

    fn vpn(&self, text: &str, out: &Output) -> Result<(), String> {
        let known = self.ask(async |bus| vpns(&bus).await)?;
        if known.is_empty() && text.is_empty() {
            out.text("This computer knows no VPN yet. Add one in the network settings");
            return Ok(());
        }
        if text.is_empty() {
            list("vpn", known, "", out);
            return Ok(());
        }
        let vpn = called(&known, |k| &k.name, text).ok_or_else(|| format!("No VPN is called “{text}”. “vpn” lists them"))?;
        if !vpn.connected {
            return self.connect(vpn, out);
        }
        self.ask::<()>(async |bus| match active(&bus).await?.get(&vpn.path) {
            Some(path) => bus.call(MANAGER, "DeactivateConnection", path).await,
            None => Ok(()),
        })?;
        out.text(&format!("Disconnected from {}", vpn.name));
        Ok(())
    }

    /// Starts a connection and waits until it is there.
    fn connect(&self, to: &Known, out: &Output) -> Result<(), String> {
        let line = |text: String| Block::Text(vec![Line::plain(&text)]);
        let block = out.block(line(format!("Connecting to {} …", to.name)));
        let path: OwnedObjectPath =
            self.ask(async |bus| bus.call(MANAGER, "ActivateConnection", &(&to.path, &to.device, nowhere())).await)?;
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end && !out.stopped() {
            // It is gone when it failed.
            let state = self
                .buses
                .on_system(async |bus| bus.properties((NM, path.as_str(), ACTIVE)).await)
                .ok()
                .and_then(|p| p.get::<u32>("State"));
            match state {
                Some(2) => {
                    out.set(block, line(format!("Connected to {}", to.name)));
                    return Ok(());
                }
                Some(0 | 1) => std::thread::sleep(Duration::from_millis(200)),
                _ => return Err(format!("Can't connect to {}. Perhaps its password has changed", to.name)),
            }
        }
        out.dim("This takes long. NetworkManager goes on trying");
        Ok(())
    }

    fn bluetooth(&self, text: &str, out: &Output) -> Result<(), String> {
        let says = |e: zbus::Error| {
            let blocked = e.to_string().contains("rfkill");
            if blocked { "Bluetooth is blocked by a switch or by airplane mode".into() } else { explain("Bluetooth", &e) }
        };
        let (adapters, known) = self.buses.on_system(async |bus| bluetooth(&bus).await).map_err(says)?;
        if adapters.is_empty() {
            return Err("This computer has no Bluetooth".into());
        }
        if let "on" | "off" = text {
            let set = async |bus: Bus| {
                for (path, _) in &adapters {
                    bus.set((BLUEZ, path.as_str(), "org.bluez.Adapter1"), "Powered", (text == "on").into()).await?;
                }
                Ok(())
            };
            self.buses.on_system(set).map_err(says)?;
            out.text(&format!("Bluetooth is {text}"));
            return Ok(());
        }
        if !adapters.iter().any(|(_, on)| *on) {
            return Err("Bluetooth is off. “bluetooth on” switches it on".into());
        }
        if text.is_empty() {
            if known.is_empty() {
                out.text("Bluetooth is on. No device is paired with this computer yet");
            } else {
                list("bluetooth", known, "battery", out);
            }
            return Ok(());
        }
        let device = called(&known, |k| &k.name, text)
            .ok_or_else(|| format!("No paired device is called “{text}”. A new one has to be paired first, in the Bluetooth settings"))?;
        let (method, done) = if device.connected { ("Disconnect", "Disconnected from") } else { ("Connect", "Connected to") };
        let patient = Buses { patience: PATIENCE, ..self.buses.clone() };
        let result: zbus::Result<()> =
            patient.on_system(async |bus| bus.call((BLUEZ, device.path.as_str(), "org.bluez.Device1"), method, &()).await);
        match result {
            Ok(()) => out.text(&format!("{done} {}", device.name)),
            // BlueZ has many names for this, such as "br-connection-page-timeout".
            Err(_) if !device.connected => return Err(format!("{} doesn't answer. Is it switched on and near?", device.name)),
            Err(e) => return Err(says(e)),
        }
        Ok(())
    }
}

impl Group for Network {
    fn commands(&self) -> &[(&str, &str, &str)] {
        &[
            ("wifi", "[on | off | <network>]", "Known networks in reach, connect to one, or Wi-Fi on and off"),
            ("vpn", "[<name>]", "The VPNs of this computer, connect or disconnect one"),
            ("bluetooth", "[on | off | <device>]", "Paired devices, connect or disconnect one, or Bluetooth on and off"),
        ]
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let text = call.args.join(" ");
        match call.name.as_str() {
            "wifi" => self.wifi(&text, out),
            "vpn" => self.vpn(&text, out),
            _ => self.bluetooth(&text, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Desk, TestBus, run};
    use launcher_core::{Source, State};
    use std::sync::{Arc, Mutex};
    use zbus::{Variant, fdo};

    /// What the pretended NetworkManager knows and was asked to do.
    #[derive(Default)]
    struct World {
        on: bool,
        blocked: bool,
        no_card: bool,
        /// The connection that is up or coming up, and how often its state was asked for.
        up: Option<(String, u32)>,
        /// No such luck with this one.
        refuses: &'static str,
        asked: Vec<String>,
    }
    type Shared = Arc<Mutex<World>>;

    fn paths(all: &[&str]) -> Vec<OwnedObjectPath> {
        all.iter().map(|p| OwnedObjectPath::try_from(*p).unwrap()).collect()
    }

    struct Manager(Shared);
    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        fn get_devices(&self) -> Vec<OwnedObjectPath> {
            if self.0.lock().unwrap().no_card { paths(&["/card/lan"]) } else { paths(&["/card/lan", "/card/gone", "/card/wifi"]) }
        }
        fn activate_connection(&self, connection: OwnedObjectPath, device: OwnedObjectPath, _object: OwnedObjectPath) -> OwnedObjectPath {
            let mut world = self.0.lock().unwrap();
            world.asked.push(format!("up {connection} {device}"));
            world.up = Some((connection.to_string(), 0));
            paths(&["/active"]).remove(0)
        }
        fn deactivate_connection(&self, active: OwnedObjectPath) {
            let mut world = self.0.lock().unwrap();
            world.asked.push(format!("down {active}"));
            world.up = None;
        }
        #[zbus(property)]
        fn active_connections(&self) -> Vec<OwnedObjectPath> {
            if self.0.lock().unwrap().up.is_some() { paths(&["/active", "/just/gone"]) } else { vec![] }
        }
        #[zbus(property)]
        fn wireless_hardware_enabled(&self) -> bool {
            !self.0.lock().unwrap().blocked
        }
        #[zbus(property)]
        fn wireless_enabled(&self) -> bool {
            self.0.lock().unwrap().on
        }
        #[zbus(property)]
        fn set_wireless_enabled(&mut self, on: bool) {
            self.0.lock().unwrap().on = on;
        }
    }

    struct Active(Shared);
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
    impl Active {
        #[zbus(property)]
        fn connection(&self) -> OwnedObjectPath {
            let up = self.0.lock().unwrap().up.as_ref().map_or("/".into(), |(path, _)| path.clone());
            paths(&[&up]).remove(0)
        }
        #[zbus(property)]
        fn state(&self) -> u32 {
            let mut world = self.0.lock().unwrap();
            let refuses = world.refuses;
            match &mut world.up {
                None => 4,
                Some((_, times)) if *times < 2 => {
                    *times += 1;
                    1
                }
                Some((path, _)) if path == refuses => 4,
                Some(_) => 2,
            }
        }
    }

    struct Card(u32);
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
    impl Card {
        #[zbus(property)]
        fn device_type(&self) -> u32 {
            self.0
        }
        #[zbus(property)]
        fn available_connections(&self) -> Vec<OwnedObjectPath> {
            paths(&["/known/home", "/known/deleted", "/known/cafe"])
        }
    }
    struct Radio;
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
    impl Radio {
        fn get_all_access_points(&self) -> Vec<OwnedObjectPath> {
            paths(&["/point/1", "/point/2", "/point/3", "/point/gone"])
        }
    }
    struct Point(&'static [u8], u8);
    #[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
    impl Point {
        #[zbus(property)]
        fn ssid(&self) -> Vec<u8> {
            self.0.into()
        }
        #[zbus(property)]
        fn strength(&self) -> u8 {
            self.1
        }
    }

    struct Saved(&'static str, &'static str, &'static [u8]);
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
    impl Saved {
        fn get_settings(&self) -> HashMap<String, HashMap<String, Variant<'static>>> {
            let connection = HashMap::from([("id".to_string(), Variant::from(self.0)), ("type".into(), self.1.into())]);
            let wifi = HashMap::from([("ssid".to_string(), Variant::from(self.2.to_vec()))]);
            HashMap::from([("connection".into(), connection), ("802-11-wireless".into(), wifi)])
        }
    }
    struct Settings;
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
    impl Settings {
        fn list_connections(&self) -> Vec<OwnedObjectPath> {
            paths(&["/known/home", "/known/deleted", "/known/work"])
        }
    }

    fn network_manager(bus: &TestBus, world: World) -> (zbus::Connection, Shared) {
        let world = Arc::new(Mutex::new(world));
        let connection = bus.host(NM, |b| {
            b.serve_at(MANAGER.1, Manager(world.clone()))
                .serve_at(SETTINGS.1, Settings)
                .serve_at("/active", Active(world.clone()))
                .serve_at("/card/lan", Card(1))
                .serve_at("/card/wifi", Card(2))
                .serve_at("/card/wifi", Radio)
                .serve_at("/point/1", Point(b"home", 30))
                .serve_at("/point/2", Point(b"home", 71))
                .serve_at("/point/3", Point(b"\xff\x00", 90))
                .serve_at("/known/home", Saved("Home", "802-11-wireless", b"home"))
                .serve_at("/known/cafe", Saved("Café \"Sol\"\n", "802-11-wireless", b"cafe"))
                .serve_at("/known/work", Saved("Work", "wireguard", b""))
        });
        (connection, world)
    }

    /// Titles and subtitles of a list.
    fn rows(desk: &Desk, line: &str) -> Vec<String> {
        let entry = desk.run(line, Source::User);
        let [Block::List(items)] = &entry.blocks[..] else { panic!("{:?}", entry.blocks) };
        items.iter().map(|i| format!("{} | {}", i.title, i.subtitle)).collect()
    }

    #[test]
    fn wifi_and_vpn() {
        let bus = TestBus::start();
        let (_nm, world) = network_manager(&bus, World { refuses: "/known/cafe", ..Default::default() });
        let asked = || std::mem::take(&mut world.lock().unwrap().asked);
        let desk = Desk::new(Network::new(&bus.buses()), &[]);
        let said = |line: &str| desk.run(line, Source::User).text();

        assert_eq!(said("wifi"), "Wi-Fi is off. “wifi on” switches it on");
        assert_eq!(said("wifi on"), "Wi-Fi is on");
        assert_eq!(rows(&desk, "wifi"), ["Home | signal 71 %", "Café \"Sol\" | not connected"]);
        assert_eq!(said("wifi home"), "Connected to Home");
        assert_eq!(asked(), ["up /known/home /card/wifi"]);
        assert_eq!(rows(&desk, "wifi")[0], "Home | connected, signal 71 %");
        assert_eq!(said("wifi home"), "Already connected to Home");
        assert!(asked().is_empty());
        assert!(said("wifi \"Café \\\"Sol\\\"\"").ends_with("Can't connect to Café \"Sol\". Perhaps its password has changed"));
        assert!(said("wifi neighbour").starts_with("No known network in reach is called “neighbour”"));

        asked();
        world.lock().unwrap().up = None;
        assert_eq!(rows(&desk, "vpn"), ["Work | not connected"]);
        assert_eq!(said("vpn work"), "Connected to Work");
        assert_eq!(rows(&desk, "vpn"), ["Work | connected"]);
        assert_eq!(said("vpn work"), "Disconnected from Work");
        assert_eq!(asked(), ["up /known/work /", "down /active"]);

        assert_eq!(said("wifi off"), "Wi-Fi is off");
        assert!(!world.lock().unwrap().on);
        world.lock().unwrap().blocked = true;
        assert_eq!(said("wifi on"), "Wi-Fi is switched off by a key or a switch on the computer");
        world.lock().unwrap().no_card = true;
        assert_eq!(said("wifi"), "This computer has no Wi-Fi");
    }

    struct Adapter(bool, bool);
    #[zbus::interface(name = "org.bluez.Adapter1")]
    impl Adapter {
        #[zbus(property)]
        fn powered(&self) -> bool {
            self.0
        }
        #[zbus(property)]
        fn set_powered(&mut self, on: bool) -> fdo::Result<()> {
            if self.1 {
                return Err(fdo::Error::Failed("Blocked through rfkill".into()));
            }
            self.0 = on;
            Ok(())
        }
    }
    struct Gadget {
        name: &'static str,
        paired: bool,
        near: bool,
        connected: bool,
    }
    #[zbus::interface(name = "org.bluez.Device1")]
    impl Gadget {
        fn connect(&mut self) -> fdo::Result<()> {
            if !self.near {
                return Err(fdo::Error::Failed("br-connection-page-timeout".into()));
            }
            self.connected = true;
            Ok(())
        }
        fn disconnect(&mut self) {
            self.connected = false;
        }
        #[zbus(property)]
        fn alias(&self) -> &str {
            self.name
        }
        #[zbus(property)]
        fn paired(&self) -> bool {
            self.paired
        }
        #[zbus(property)]
        fn connected(&self) -> bool {
            self.connected
        }
        #[zbus(property)]
        fn adapter(&self) -> OwnedObjectPath {
            paths(&["/org/bluez/hci0"]).remove(0)
        }
    }
    struct Battery;
    #[zbus::interface(name = "org.bluez.Battery1")]
    impl Battery {
        #[zbus(property)]
        fn percentage(&self) -> u8 {
            64
        }
    }

    #[test]
    fn bluetooth_devices() {
        let bus = TestBus::start();
        let desk = Desk::new(Network::new(&bus.buses()), &[]);
        let said = |line: &str| desk.run(line, Source::User).text();
        assert_eq!(said("bluetooth"), "Bluetooth isn't available on this computer");
        let gadget = |name, paired, near| Gadget { name, paired, near, connected: false };
        let bluez = bus.host(BLUEZ, |b| {
            b.serve_at("/", fdo::ObjectManager)
                .serve_at("/org/bluez/hci0", Adapter(false, false))
                .serve_at("/org/bluez/hci0/dev_1", gadget("Headphones", true, true))
                .serve_at("/org/bluez/hci0/dev_1", Battery)
                .serve_at("/org/bluez/hci0/dev_2", gadget("Keyboard", true, false))
                .serve_at("/org/bluez/hci0/dev_3", gadget("Somebody's TV", false, true))
        });
        assert_eq!(said("bluetooth"), "Bluetooth is off. “bluetooth on” switches it on");
        assert_eq!(said("bluetooth on"), "Bluetooth is on");
        assert_eq!(rows(&desk, "bluetooth"), ["Headphones | battery 64 %", "Keyboard | not connected"]);
        assert_eq!(said("bluetooth head"), "Connected to Headphones");
        assert_eq!(rows(&desk, "bluetooth")[0], "Headphones | connected, battery 64 %");
        assert_eq!(said("bluetooth \"Headphones\""), "Disconnected from Headphones");
        assert_eq!(
            desk.run("bluetooth keyboard", Source::User).state,
            State::Failed("Keyboard doesn't answer. Is it switched on and near?".into())
        );
        assert!(said("bluetooth tv").starts_with("No paired device is called “tv”"));
        assert_eq!(said("bluetooth off"), "Bluetooth is off");
        drop(bluez);

        let _blocked = bus.host(BLUEZ, |b| b.serve_at("/", fdo::ObjectManager).serve_at("/org/bluez/hci0", Adapter(false, true)));
        assert_eq!(said("bluetooth on"), "Bluetooth is blocked by a switch or by airplane mode");
        assert!(run(&Network::new(&Buses::current()), "wifi").unwrap_err().ends_with("there is no message bus"));
    }
}
