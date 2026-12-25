//! `schedule`: one run of the plugin at a time that it names. The thread behind the timers starts it, see background.rs.
use crate::api::once_more;
use crate::outside::CHANGES;
use crate::run::Run;
use crate::time;
use crate::values::Args;
use serde::Deserialize;
use serde_json::{Value, json};

/// How far ahead, in seconds, and how much the plugin may give along.
const AHEAD: f64 = 366.0 * 86400.0;
const DATA: usize = 4096;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Options {
    name: Option<String>,
    data: Value,
}

/// Whether a plugin may plan this. Also for one out of a backup, which anybody can have written.
pub fn check(at: f64, name: Option<&str>, data: &str) -> Result<(), String> {
    if at.is_nan() || at > time::now() + AHEAD {
        return Err("the time is in seconds since 1970, as from time.now(), and a year ahead at most".into());
    }
    if name.is_some_and(|n| n.is_empty() || n.len() > 100) {
        return Err("a name has 1 to 100 bytes".into());
    }
    if data.len() > DATA {
        return Err(format!("the data can have {} KB at most. Keep more than that in the store", DATA >> 10));
    }
    Ok(())
}

pub fn call(run: &mut Run, a: &Args) -> Result<Value, String> {
    let id = run.plugin.id.clone();
    if a.name == "schedule.list" {
        let all = run.host.keep(&run.plugin, false, |db| db.plans(&id))?;
        let data = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
        return Ok(all.iter().map(|p| json!({ "name": p.name, "at": p.at, "data": data(&p.data) })).collect());
    }
    once_more(&mut run.used.changes, CHANGES, "changes")?;
    if a.name == "schedule.cancel" {
        let name = a.text(0, "name")?;
        return run.host.keep(&run.plugin, true, |db| db.unplan(&id, &name)).map(Value::from);
    }
    let (at, o): (f64, Options) = (a.number(0, "time")?, a.options(1)?);
    let (now, data) = (time::now(), o.data.to_string());
    check(at, o.name.as_deref(), &data).map_err(|e| format!("schedule.at: {e}"))?;
    // One in the past comes at once. Not a moment too early: the plugin may look at the clock.
    let at = at.max(now).ceil() as i64;
    let name = run.host.keep(&run.plugin, true, |db| db.plan(&id, o.name, at, &data))?;
    run.host.bell.ring();
    Ok(name.into())
}
