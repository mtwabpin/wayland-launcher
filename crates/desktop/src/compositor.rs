//! The open windows and the workspaces, as the compositor reports them. A thread with a Wayland connection of its own keeps the list
//! up to date and sleeps in between, so that a search never waits.
use launcher_core::entry::clean;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use wayland_client::globals::{BindError, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::{self as group, ExtWorkspaceGroupHandleV1 as Group},
    ext_workspace_handle_v1::{self as workspace, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self as workspaces, ExtWorkspaceManagerV1},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as toplevel, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self as toplevels, ZwlrForeignToplevelManagerV1},
};

/// Longer titles are cut: nobody reads them, and every key press goes through them.
const TITLE: usize = 300;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    /// Counts from 1 for each run of the launcher.
    pub id: u64,
    pub title: String,
    /// "firefox", "org.gnome.Nautilus"
    pub app: String,
    pub active: bool,
    pub minimized: bool,
    /// When it was last the active one: higher is later, 0 is not since the launcher started.
    pub used: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    pub active: bool,
    pub urgent: bool,
    hidden: bool,
}

#[derive(Default)]
pub struct Compositor {
    state: Mutex<State>,
    ready: Condvar,
}

#[derive(Default)]
struct State {
    link: Link,
    windows: Vec<Known<Window, ZwlrForeignToplevelHandleV1>>,
    workspaces: Vec<Known<Workspace, ExtWorkspaceHandleV1>>,
    last: u64,
}

struct Known<T, H> {
    is: T,
    handle: H,
    /// Its first description is complete.
    complete: bool,
}

#[derive(Default)]
enum Link {
    #[default]
    Starting,
    Up {
        connection: Connection,
        seat: Option<WlSeat>,
        windows: bool,
        workspaces: Option<ExtWorkspaceManagerV1>,
    },
    /// Why there is none.
    Down(String),
}

impl Compositor {
    /// Follows the compositor of this session, until it is gone.
    pub fn follow(self: &Arc<Self>) {
        let me = self.clone();
        let work = move || {
            let why = match Connection::connect_to_env().map_err(|_| "This works only in a Wayland session".to_string()) {
                Ok(connection) => me.listen(connection),
                Err(why) => why,
            };
            let mut state = me.state.lock().unwrap();
            *state = State { link: Link::Down(why), last: state.last, ..State::default() };
            me.ready.notify_all();
        };
        std::thread::Builder::new().name("compositor".into()).spawn(work).expect("a thread");
    }

    #[cfg(test)]
    pub fn gone(&self, why: &str) {
        self.state.lock().unwrap().link = Link::Down(why.into());
    }

    /// Returns why it ended.
    fn listen(self: &Arc<Self>, connection: Connection) -> String {
        let lost = |e: &dyn std::fmt::Display| format!("The connection to the compositor is lost: {e}");
        let (globals, mut queue) = match registry_queue_init::<Follower>(&connection) {
            Ok(all) => all,
            Err(e) => return lost(&e),
        };
        let handle = queue.handle();
        let toplevels: Result<ZwlrForeignToplevelManagerV1, BindError> = globals.bind(&handle, 1..=3, ());
        let up = Link::Up {
            seat: globals.bind(&handle, 1..=1, ()).ok(),
            windows: toplevels.is_ok(),
            workspaces: globals.bind(&handle, 1..=1, ()).ok(),
            connection,
        };
        let mut follower = Follower(self.clone());
        // Until the first list is here, commands would find nothing.
        if let Err(e) = queue.roundtrip(&mut follower) {
            return lost(&e);
        }
        self.state.lock().unwrap().link = up;
        self.ready.notify_all();
        loop {
            if let Err(e) = queue.blocking_dispatch(&mut follower) {
                return lost(&e);
            }
        }
    }

    /// The windows, the one used last first. For a search: no waiting, and empty when there is no list.
    pub fn windows(&self) -> Vec<Window> {
        let state = self.state.lock().unwrap();
        let mut out: Vec<Window> = state.windows.iter().filter(|w| w.complete).map(|w| w.is.clone()).collect();
        out.sort_by_key(|w| std::cmp::Reverse((w.active, w.used)));
        out
    }

    pub fn workspaces(&self) -> Vec<Workspace> {
        self.state.lock().unwrap().workspaces.iter().filter(|w| w.complete && !w.is.hidden).map(|w| w.is.clone()).collect()
    }

    /// An error says in a sentence why there is no list of windows. Right after the start it waits a moment.
    pub fn can_list_windows(&self) -> Result<(), String> {
        self.with(|link, _| match link {
            Link::Up { windows: true, .. } => Ok(()),
            _ => Err("This compositor doesn't tell other programs which windows are open".into()),
        })
    }
    pub fn can_list_workspaces(&self) -> Result<(), String> {
        self.with(|link, _| match link {
            Link::Up { workspaces: Some(_), .. } => Ok(()),
            _ => Err("This compositor doesn't tell other programs about its workspaces".into()),
        })
    }

    pub fn focus(&self, id: u64) -> Result<(), String> {
        self.window(id, |window, seat| {
            window.activate(seat.ok_or("This session has no keyboard or mouse")?);
            Ok(())
        })
    }
    /// Asks it to close. A program with unsaved work may ask first and stay.
    pub fn close(&self, id: u64) -> Result<(), String> {
        self.window(id, |window, _| {
            window.close();
            Ok(())
        })
    }
    pub fn switch(&self, workspace: u64) -> Result<(), String> {
        self.with(|link, state| {
            let Link::Up { workspaces: Some(manager), .. } = link else { return Err("This compositor has no workspaces".into()) };
            state.workspaces.iter().find(|w| w.is.id == workspace).ok_or("This workspace no longer exists")?.handle.activate();
            manager.commit();
            Ok(())
        })
    }

    fn window(&self, id: u64, ask: impl FnOnce(&ZwlrForeignToplevelHandleV1, Option<&WlSeat>) -> Result<(), String>) -> Result<(), String> {
        self.with(|link, state| {
            let window = state.windows.iter().find(|w| w.is.id == id).ok_or("This window is closed already")?;
            let Link::Up { seat, .. } = link else { return Err("There is no compositor".into()) };
            ask(&window.handle, seat.as_ref())
        })
    }

    /// Does something with the connection, and sends it off.
    fn with(&self, work: impl FnOnce(&Link, &State) -> Result<(), String>) -> Result<(), String> {
        let state = self.state.lock().unwrap();
        let starting = |s: &mut State| matches!(s.link, Link::Starting);
        let state = self.ready.wait_timeout_while(state, Duration::from_secs(2), starting).unwrap().0;
        match &state.link {
            Link::Starting => return Err("The compositor doesn't answer".into()),
            Link::Down(why) => return Err(why.clone()),
            Link::Up { .. } => work(&state.link, &state)?,
        }
        let Link::Up { connection, .. } = &state.link else { return Ok(()) };
        connection.flush().map_err(|e| format!("The compositor doesn't listen: {e}"))
    }
}

impl State {
    fn next_number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

/// Where the events of the connection end up.
struct Follower(Arc<Compositor>);

impl Follower {
    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.0.state.lock().unwrap());
    }
}

fn tidy(text: &str) -> String {
    clean(text).chars().take(TITLE).collect()
}

/// The numbers of an array event.
fn numbers(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|b| u32::from_ne_bytes(*b))
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Follower {
    fn event(me: &mut Self, _: &ZwlrForeignToplevelManagerV1, event: toplevels::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let toplevels::Event::Toplevel { toplevel } = event {
            me.change(|s| {
                let is = Window { id: s.next_number(), ..Window::default() };
                s.windows.push(Known { is, handle: toplevel, complete: false });
            });
        }
    }
    event_created_child!(Follower, ZwlrForeignToplevelManagerV1, [toplevels::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Follower {
    fn event(me: &mut Self, handle: &ZwlrForeignToplevelHandleV1, event: toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        me.change(|s| {
            let now = s.next_number();
            let Some(at) = s.windows.iter().position(|w| w.handle == *handle) else { return };
            let window = &mut s.windows[at];
            match event {
                toplevel::Event::Title { title } => window.is.title = tidy(&title),
                toplevel::Event::AppId { app_id } => window.is.app = tidy(&app_id),
                toplevel::Event::State { state } => {
                    let has = |what: toplevel::State| numbers(&state).any(|n| n == what as u32);
                    let was = window.is.active;
                    (window.is.active, window.is.minimized) = (has(toplevel::State::Activated), has(toplevel::State::Minimized));
                    if window.is.active || was {
                        window.is.used = now;
                    }
                }
                toplevel::Event::Done => window.complete = true,
                toplevel::Event::Closed => {
                    s.windows.remove(at);
                    handle.destroy();
                }
                _ => {}
            }
        });
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for Follower {
    fn event(me: &mut Self, _: &ExtWorkspaceManagerV1, event: workspaces::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            workspaces::Event::Workspace { workspace } => me.change(|s| {
                let is = Workspace { id: s.next_number(), ..Workspace::default() };
                s.workspaces.push(Known { is, handle: workspace, complete: false });
            }),
            workspaces::Event::Done => me.change(|s| s.workspaces.iter_mut().for_each(|w| w.complete = true)),
            _ => {}
        }
    }
    event_created_child!(Follower, ExtWorkspaceManagerV1, [
        workspaces::EVT_WORKSPACE_GROUP_OPCODE => (Group, ()),
        workspaces::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for Follower {
    fn event(me: &mut Self, handle: &ExtWorkspaceHandleV1, event: workspace::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        me.change(|s| {
            let Some(at) = s.workspaces.iter().position(|w| w.handle == *handle) else { return };
            let is = &mut s.workspaces[at].is;
            match event {
                workspace::Event::Name { name } => is.name = tidy(&name),
                workspace::Event::State { state } => {
                    let state = match state {
                        WEnum::Value(state) => state,
                        WEnum::Unknown(bits) => workspace::State::from_bits_truncate(bits),
                    };
                    let has = |what| state.contains(what);
                    (is.active, is.urgent, is.hidden) =
                        (has(workspace::State::Active), has(workspace::State::Urgent), has(workspace::State::Hidden));
                }
                workspace::Event::Removed => {
                    s.workspaces.remove(at);
                    handle.destroy();
                }
                _ => {}
            }
        });
    }
}

impl Dispatch<Group, ()> for Follower {
    fn event(_: &mut Self, handle: &Group, event: group::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let group::Event::Removed = event {
            handle.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Follower {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Follower: ignore WlSeat);
