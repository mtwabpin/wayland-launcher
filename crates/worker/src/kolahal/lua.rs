//! Lua as Kolahal's plugins know it. The limits are those of every plugin: see `crate::lua::bare`.
use super::values::{LARGE, MOST, OBJECT, VALUE, weigh};
use super::{Fault, Given, Native, globals};
use crate::lua::{bare, fault};
use mlua::chunk::ChunkMode;
use mlua::{Function, Lua, LuaString, MultiValue, Table, Value};
use serde_json::Value as Json;

pub struct State {
    lua: Lua,
    /// Makes one text of what the plugin returned.
    render: Function,
    /// Calls a function of `tty.screen`.
    screen: Function,
}

impl State {
    pub fn new(mem: usize, native: Native, given: &Given, options: &Json) -> Result<State, Fault> {
        let make = || {
            let (lua, compile) = bare(mem)?;
            let call = lua.create_function(move |lua, (name, args): (String, MultiValue)| {
                let mut room = MOST;
                let args = args.iter().map(|v| to_json(v, 0, &mut room)).collect::<Result<Vec<_>, _>>();
                reply(lua, args.and_then(|a| native(&name, &a)))
            })?;
            let encode = lua.create_function(|lua, v: Value| match to_json(&v, 0, &mut MOST.clone()) {
                Ok(v) => Ok((true, lua.create_string(v.to_string())?)),
                Err(e) => Ok((false, lua.create_string(e)?)),
            })?;
            let decode = lua.create_function(|lua, s: LuaString| {
                let bytes = s.as_bytes();
                if weigh(&bytes) > 2 * MOST {
                    return reply(lua, Err(LARGE.into()));
                }
                let value = serde_json::from_slice(&bytes).map_err(|_| match bytes.trim_ascii_start().first() {
                    Some(b'<') => "Not JSON: an HTML or XML page".to_string(),
                    _ => format!("Not JSON: {} characters of text", s.to_string_lossy().chars().count()),
                });
                reply(lua, value)
            })?;
            let spent = lua.create_function(|_, ()| Ok(crate::used_ns() as f64 / 1e9))?;
            for (name, value) in globals(given, options) {
                lua.globals().set(name, from_json(&lua, &value)?)?;
            }
            let prelude = lua.load(include_str!("prelude.lua")).set_name("=launcher").into_function()?;
            let (render, screen) = prelude.call((call, compile, encode, decode, spent))?;
            mlua::Result::Ok(State { lua, render, screen })
        };
        make().map_err(fault)
    }

    /// What the plugin returned, as one line.
    pub fn run(&self, file: &str, source: &str) -> Result<Option<String>, Fault> {
        let chunk = self.lua.load(source).set_name(format!("@{file}")).set_mode(ChunkMode::Text);
        let said: MultiValue = chunk.eval().map_err(fault)?;
        let line: Option<LuaString> = self.render.call(said).map_err(fault)?;
        Ok(line.map(|l| l.to_string_lossy()))
    }

    pub fn on(&self, name: &str, args: &[Json]) -> Result<bool, Fault> {
        let call = || {
            let mut values = vec![Value::String(self.lua.create_string(name)?)];
            for a in args {
                values.push(from_json(&self.lua, a)?);
            }
            self.screen.call::<Value>(MultiValue::from_vec(values))
        };
        call().map(|v| v != Value::Boolean(false)).map_err(fault)
    }
}

/// True and a value, or false and the error as text.
fn reply(lua: &Lua, result: Result<Json, String>) -> mlua::Result<(bool, Value)> {
    Ok(match result {
        Ok(value) => (true, from_json(lua, &value)?),
        Err(text) => (false, Value::String(lua.create_string(text)?)),
    })
}

/// More loosely than for our own plugins, as Kolahal does it: a table can have gaps and names at once, and what can't be sent is left out.
/// `room`: what is left of the memory for it.
fn to_json(v: &Value, depth: usize, room: &mut usize) -> Result<Json, String> {
    let size = match v {
        Value::Table(_) => OBJECT,
        Value::String(s) => VALUE + s.as_bytes().len(),
        _ => VALUE,
    };
    *room = room.checked_sub(size).ok_or(LARGE)?;
    if depth > 64 {
        return Err("this table is nested too deeply, or contains itself".into());
    }
    Ok(match v {
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => (*i).into(),
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
        Value::Number(n) => (*n).into(),
        Value::String(s) => Json::String(s.to_string_lossy()),
        Value::Table(t) => table(t, depth, room)?,
        _ => Json::Null,
    })
}
fn table(t: &Table, depth: usize, room: &mut usize) -> Result<Json, String> {
    let mut all: Vec<(Value, Json)> = vec![];
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| e.to_string())?;
        if !matches!(v, Value::Function(_)) {
            all.push((k, to_json(&v, depth + 1, room)?));
        }
    }
    let place = |k: &Value| match k {
        Value::Integer(i) => usize::try_from(*i).ok().filter(|i| (1..=all.len()).contains(i)),
        _ => None,
    };
    if !all.is_empty() && all.iter().all(|(k, _)| place(k).is_some()) {
        let places: Vec<usize> = all.iter().filter_map(|(k, _)| place(k)).collect();
        let mut list = vec![Json::Null; all.len()];
        for (i, (_, v)) in places.into_iter().zip(all) {
            list[i - 1] = v;
        }
        return Ok(list.into());
    }
    let mut object = serde_json::Map::new();
    for (k, v) in all {
        let name = match k {
            Value::String(s) => s.to_string_lossy(),
            Value::Integer(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Boolean(b) => b.to_string(),
            _ => continue,
        };
        object.insert(name, v);
    }
    Ok(object.into())
}

/// Null is nil everywhere, also in a list.
fn from_json(lua: &Lua, v: &Json) -> mlua::Result<Value> {
    Ok(match v {
        Json::Null => Value::Nil,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Number(n) => n.as_i64().map_or_else(|| Value::Number(n.as_f64().unwrap_or(0.0)), Value::Integer),
        Json::String(s) => Value::String(lua.create_string(s)?),
        Json::Array(a) => {
            let t = lua.create_table_with_capacity(a.len(), 0)?;
            for (i, v) in a.iter().enumerate().filter(|(_, v)| !v.is_null()) {
                t.raw_set(i + 1, from_json(lua, v)?)?;
            }
            Value::Table(t)
        }
        Json::Object(o) => {
            let t = lua.create_table_with_capacity(0, o.len())?;
            for (k, v) in o {
                t.raw_set(k.as_str(), from_json(lua, v)?)?;
            }
            Value::Table(t)
        }
    })
}
