//! Music and video players, over MPRIS.
use crate::bus::{Bus, Buses, Properties, explain};
use crate::controls::{Group, row};
use launcher_core::entry::clean;
use launcher_core::{Action, Block, Call, Icon, Item, Kind, Output};
use std::collections::HashMap;
use std::time::Duration;
use zbus::OwnedVariant;

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// What people type for “skip”.
const NEXT: &str = "next";

pub struct Media {
    buses: Buses,
}

struct Player {
    /// Its name on the bus.
    service: String,
    /// "Firefox"
    name: String,
    status: Status,
    title: String,
    by: String,
    can: Can,
}

#[derive(Clone, Copy, PartialEq, PartialOrd, Eq, Ord)]
enum Status {
    Playing,
    Paused,
    Stopped,
}

struct Can {
    play: bool,
    pause: bool,
    next: bool,
    previous: bool,
}

impl Media {
    /// A player that hangs must not take long: there are others.
    pub fn new(buses: &Buses) -> Media {
        Media { buses: Buses { patience: Duration::from_secs(1), ..buses.clone() } }
    }

    /// The players that fit the text, those that play first.
    fn players(&self, text: &str) -> Result<Vec<Player>, String> {
        let all = self.buses.on_session(async |bus| {
            let mut out = vec![];
            for service in bus.names().await? {
                let short = service.strip_prefix("org.mpris.MediaPlayer2.");
                // playerctld repeats what another player says.
                let Some(short) = short.filter(|s| *s != "playerctld") else { continue };
                if let Ok(player) = player(&bus, &service, short).await {
                    out.push(player);
                }
            }
            Ok(out)
        });
        let mut all = all.map_err(|e| explain("The players", &e))?;
        let small = text.to_lowercase();
        let fits = |p: &Player| p.name.to_lowercase().contains(&small) || p.service.to_lowercase().contains(&small);
        if all.is_empty() {
            return Err("No player is open".into());
        }
        all.retain(fits);
        all.sort_by_key(|p| p.status);
        if all.is_empty() { Err(format!("No player is called “{text}”. “playing” lists them")) } else { Ok(all) }
    }

    fn tell(&self, player: &Player, method: &str) -> Result<(), String> {
        self.buses
            .on_session(async |bus| bus.call((&player.service, PATH, PLAYER), method, &()).await)
            .map_err(|e| explain(&format!("The player {}", player.name), &e))
    }
}

async fn player(bus: &Bus, service: &str, short: &str) -> zbus::Result<Player> {
    let playing = bus.properties((service, PATH, PLAYER)).await?;
    let root = bus.properties((service, PATH, ROOT)).await.unwrap_or_default();
    let song = Properties(playing.get::<HashMap<String, OwnedVariant>>("Metadata").unwrap_or_default());
    let tidy = |text: String| clean(&text).chars().take(200).collect::<String>();
    // Some send one name where the specification wants a list.
    let artists = song.get::<Vec<String>>("xesam:artist").or_else(|| song.get("xesam:artist").map(|one| vec![one])).unwrap_or_default();
    let can = |what: &str| playing.get(what).unwrap_or(true);
    Ok(Player {
        service: service.into(),
        name: root.get("Identity").map(tidy).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| short.into()),
        status: match playing.get::<String>("PlaybackStatus").as_deref() {
            Some("Playing") => Status::Playing,
            Some("Paused") => Status::Paused,
            _ => Status::Stopped,
        },
        title: tidy(song.get("xesam:title").unwrap_or_default()),
        by: tidy(artists.join(", ")),
        can: Can { play: can("CanPlay"), pause: can("CanPause"), next: can("CanGoNext"), previous: can("CanGoPrevious") },
    })
}

impl Player {
    /// "Song by Somebody in Firefox"
    fn song(&self) -> String {
        match (self.title.as_str(), self.by.as_str()) {
            ("", _) => self.name.clone(),
            (title, "") => format!("“{title}” in {}", self.name),
            (title, by) => format!("“{title}” by {by} in {}", self.name),
        }
    }

    fn item(&self) -> Item {
        // The last part of the name on the bus tells two windows of the same player apart.
        let run = |command: &str| Action::Run(format!("{command} {}", &self.service[ROOT.len() + 1..]));
        let (state, enter) = match self.status {
            Status::Playing => ("playing", run("pause")),
            Status::Paused => ("paused", run("play")),
            Status::Stopped => ("stopped", run("play")),
        };
        let about = [self.by.as_str(), self.name.as_str(), state];
        Item {
            id: self.service.clone(),
            title: if self.title.is_empty() { self.name.clone() } else { self.title.clone() },
            subtitle: about.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", "),
            icon: Icon::Builtin("command".into()),
            kind: Kind::Command,
            matched: vec![],
            score: 0,
            action: enter,
            more: vec![("Next".into(), run("skip")), ("Previous".into(), run("previous"))],
            choice: Default::default(),
            provider: String::new(),
        }
    }
}

impl Group for Media {
    fn commands(&self) -> &[(&str, &str, &str)] {
        &[
            ("playing", "[<player>]", "What is playing. Enter pauses it or goes on"),
            ("play", "[<player>]", "Go on playing"),
            ("pause", "[<player>]", "Pause everything that plays"),
            ("skip", "[<player>]", "Go on to the song or video after this one"),
            ("previous", "[<player>]", "The previous song or video"),
        ]
    }

    /// “next” is no command, because it begins a date, such as “next friday”. Alone it means the next song.
    fn accepts(&self, line: &str) -> bool {
        line.trim() == NEXT
    }
    fn search(&self, text: &str) -> Vec<Item> {
        if text.is_empty() || !NEXT.starts_with(text) {
            return vec![];
        }
        // As for a command: its name, or its beginning.
        let score = if text == NEXT { 1500 } else { 790 };
        let matched = (0..text.len() as u32).collect();
        vec![Item {
            title: NEXT.into(),
            matched,
            score,
            action: Action::Run(NEXT.into()),
            ..row(NEXT, "", "The next song or video".into())
        }]
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let name = if call.name.is_empty() { "skip" } else { &call.name };
        let players = self.players(&call.args.join(" "))?;
        let first = &players[0];
        let cant = |what: &str| Err(format!("The player {} can't {what} now", first.name));
        match name {
            "playing" => drop(out.block(Block::List(players.iter().map(Player::item).collect()))),
            "play" if first.status == Status::Playing => out.text(&format!("{} is playing already", first.song())),
            "play" if !first.can.play => return cant("play"),
            "play" => {
                self.tell(first, "Play")?;
                out.text(&format!("Playing {}", first.song()));
            }
            "pause" => {
                let mut playing = players.iter().filter(|p| p.status == Status::Playing).peekable();
                if playing.peek().is_none() {
                    out.text("Nothing is playing");
                }
                for player in playing {
                    // A live stream can't pause, but it can stop.
                    self.tell(player, if player.can.pause { "Pause" } else { "Stop" })?;
                    out.text(&format!("Paused {}", player.song()));
                }
            }
            "skip" if !first.can.next => return cant("go to the next one"),
            "previous" if !first.can.previous => return cant("go to the previous one"),
            _ => {
                let (method, which) = if name == "skip" { ("Next", "next") } else { ("Previous", "previous") };
                self.tell(first, method)?;
                out.text(&format!("{} goes to the {which} one", first.name));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Desk, TestBus, run};
    use launcher_core::{Source, State};
    use std::sync::{Arc, Mutex};
    use zbus::Variant;

    #[derive(Clone, Default)]
    struct Pretended {
        status: &'static str,
        metadata: Vec<(&'static str, Variant<'static>)>,
        no_next: bool,
        hangs: bool,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Pretended {
        fn note(&self, what: &str) {
            self.asked.lock().unwrap().push(what.into());
        }
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Pretended {
        fn play(&self) {
            self.note("play");
        }
        fn pause(&self) {
            self.note("pause");
        }
        fn next(&self) {
            self.note("next");
        }
        fn previous(&self) {
            self.note("previous");
        }
        #[zbus(property)]
        async fn playback_status(&self) -> String {
            if self.hangs {
                std::future::pending::<()>().await;
            }
            self.status.into()
        }
        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, Variant<'static>> {
            self.metadata.iter().map(|(k, v)| (k.to_string(), v.try_clone().unwrap())).collect()
        }
        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            !self.no_next
        }
    }

    fn serve(bus: &TestBus, name: &str, player: &Pretended) -> zbus::Connection {
        bus.serve(&format!("org.mpris.MediaPlayer2.{name}"), PATH, player.clone())
    }

    #[test]
    fn several_players() {
        let bus = TestBus::start();
        let media = Media::new(&bus.buses());
        assert_eq!(run(&media, "pause").unwrap_err(), "No player is open");

        let song = vec![
            ("xesam:title", Variant::from("Blue\u{202e} Train\n")),
            ("xesam:artist", Variant::from(vec!["John Coltrane", "Lee Morgan"])),
        ];
        let tape = Pretended { status: "Paused", metadata: song, ..Default::default() };
        // As some browsers do it: one name instead of a list, and nothing else.
        let film = Pretended {
            status: "Playing",
            metadata: vec![("xesam:artist", Variant::from("Somebody"))],
            no_next: true,
            ..Default::default()
        };
        let (_a, _b) = (serve(&bus, "tape", &tape), serve(&bus, "firefox.instance_1", &film));
        let _c = serve(&bus, "playerctld", &film);
        let asked = |p: &Pretended| std::mem::take(&mut *p.asked.lock().unwrap());

        assert_eq!(run(&media, "playing").unwrap(), "firefox.instance_1\nBlue Train");
        assert_eq!(run(&media, "play tape").unwrap(), "Playing “Blue Train” by John Coltrane, Lee Morgan in tape");
        assert_eq!(asked(&tape), ["play"]);
        assert!(run(&media, "play").unwrap().contains("is playing already"));
        assert_eq!(run(&media, "skip").unwrap_err(), "The player firefox.instance_1 can't go to the next one now");
        run(&media, "skip TAPE").unwrap();
        run(&media, "previous tape").unwrap();
        assert_eq!(asked(&tape), ["next", "previous"]);
        // “next” does the same as a whole line. With more behind it, it isn't about music.
        let desk = Desk::new(Media::new(&bus.buses()), &[]);
        let failed = |line: &str| if let State::Failed(why) = desk.run(line, Source::User).state { why } else { String::new() };
        assert_eq!(failed("next"), "The player firefox.instance_1 can't go to the next one now");
        assert!(!Media::new(&bus.buses()).accepts("next friday"));
        assert_eq!(["next", "ne"].map(|text| desk.search(text)[0].title.clone()), ["next", "next"]);
        assert_eq!(run(&media, "pause").unwrap(), "Paused firefox.instance_1");
        assert_eq!((asked(&film), asked(&tape)), (vec!["pause".to_string()], vec![]));
        assert_eq!(run(&media, "pause tape").unwrap(), "Nothing is playing");
        assert_eq!(run(&media, "play vlc").unwrap_err(), "No player is called “vlc”. “playing” lists them");
    }

    #[test]
    fn a_player_that_hangs_and_no_bus() {
        let bus = TestBus::start();
        let media = Media { buses: Buses { patience: Duration::from_millis(200), ..bus.buses() } };
        let (stuck, fine) = (Pretended { hangs: true, ..Default::default() }, Pretended { status: "Playing", ..Default::default() });
        let (_a, _b) = (serve(&bus, "a_stuck", &stuck), serve(&bus, "b_fine", &fine));
        assert_eq!(run(&media, "pause").unwrap(), "Paused b_fine");
        assert_eq!(run(&Media::new(&Buses::current()), "pause").unwrap_err(), "The players can't be reached: there is no message bus");
    }
}
