//! Which monitors there are, for images of exactly their size.
use launcher_shader::provider::Monitor;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, Transform, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};

struct List(Vec<(Monitor, bool)>);

pub fn list() -> Result<Vec<Monitor>, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("No Wayland compositor: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<List>(&conn).map_err(|e| e.to_string())?;
    let mut list = List(vec![]);
    for g in globals.contents().clone_list().into_iter().filter(|g| g.interface == WlOutput::interface().name) {
        let _: WlOutput = globals.registry().bind(g.name, g.version.min(4), &queue.handle(), list.0.len());
        list.0.push((Monitor { name: format!("monitor-{}", g.name), width: 0, height: 0 }, false));
    }
    queue.roundtrip(&mut list).map_err(|e| e.to_string())?;
    let turned = |(m, turned): (Monitor, bool)| if turned { Monitor { width: m.height, height: m.width, ..m } } else { m };
    Ok(list.0.into_iter().map(turned).filter(|m| m.width > 0 && m.height > 0).collect())
}

impl Dispatch<WlOutput, usize> for List {
    fn event(list: &mut List, _: &WlOutput, event: wl_output::Event, i: &usize, _: &Connection, _: &QueueHandle<List>) {
        let (m, turned) = &mut list.0[*i];
        match event {
            wl_output::Event::Name { name } => m.name = name,
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => {
                (m.width, m.height) = (width.max(0) as u32, height.max(0) as u32);
            }
            wl_output::Event::Geometry { transform: WEnum::Value(t), .. } => {
                *turned = matches!(t, Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for List {
    fn event(_: &mut List, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<List>) {}
}
