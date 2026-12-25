//! Lua: runs the plugin's file and calls its handlers, within limits for memory and time. What a script finds is made in prelude.lua.
use super::{Fault, check_time, request};
use crate::base::Values;
use mlua::chunk::ChunkMode;
use mlua::{Error, Function, HookTriggers, Lua, LuaOptions, LuaString, MultiValue, StdLib, Table, Value, VmState};
use serde_json::Value as Json;

/// As many values as a statement can take.
const PLACES: i64 = 32766;

pub struct Engine {
    lua: Lua,
    dispatch: Function,
}

pub fn fault(e: Error) -> Fault {
    match e {
        Error::MemoryError(_) => Fault::Memory,
        Error::CallbackError { cause, .. } => fault((*cause).clone()),
        Error::RuntimeError(text) if text.starts_with("not enough memory") => Fault::Memory,
        Error::SyntaxError { message, .. } | Error::RuntimeError(message) => {
            Fault::Error(message.split("\nstack traceback:").next().unwrap_or_default().into())
        }
        e => Fault::Error(e.to_string()),
    }
}

/// A Lua with all limits, and without what could reach out of it. The function compiles text: `load`, which is a global already.
/// Whatever runs scripts starts from this, so there is one place for the limits.
pub fn bare(mem: usize) -> mlua::Result<(Lua, Function)> {
    // No io, os, package or debug.
    let libs = StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH;
    let lua = Lua::new_with(libs, LuaOptions::default())?;
    lua.set_memory_limit(mem)?;
    let g = lua.globals();
    // The base library opens files with the first two, `warn` writes to standard error, and `load` accepts bytecode, which can
    // corrupt memory.
    for name in ["dofile", "loadfile", "warn"] {
        g.set(name, Value::Nil)?;
    }
    let compile = |lua: &Lua, source: &LuaString, name: &str, env: Option<Table>| {
        let source = source.as_bytes();
        let mut chunk = lua.load(&*source).set_mode(ChunkMode::Text).set_name(name);
        if let Some(env) = env {
            chunk = chunk.set_environment(env);
        }
        match chunk.into_function() {
            Ok(f) => Ok((Value::Function(f), Value::Nil)),
            Err(Error::MemoryError(e)) => Err(Error::MemoryError(e)),
            Err(e) => {
                let Fault::Error(text) = fault(e) else { return Err(Error::MemoryError(String::new())) };
                Ok((Value::Nil, Value::String(lua.create_string(text)?)))
            }
        }
    };
    let load = lua.create_function(move |lua, (s, name, _mode, env): (LuaString, Option<String>, Value, Option<Table>)| {
        compile(lua, &s, name.as_deref().unwrap_or("=load"), env)
    })?;
    g.set("load", &load)?;
    // The global hook also covers coroutines.
    lua.set_global_hook(HookTriggers::new().every_nth_instruction(10_000), |_, _| {
        check_time();
        Ok(VmState::Continue)
    })?;
    Ok((lua, load))
}

impl Engine {
    pub fn new(mem: usize) -> mlua::Result<Engine> {
        let (lua, load) = bare(mem)?;
        lua.globals().set("null", Value::NULL)?;
        let ask = lua.create_function(|lua, values: MultiValue| {
            let mut list = values.iter().map(|v| to_json(v, 0)).collect::<Result<Vec<_>, _>>();
            if let Ok(l) = &mut list {
                while l.last() == Some(&Json::Null) {
                    l.pop();
                }
            }
            let answer = list.and_then(|l| request(Json::Array(l).to_string().as_bytes()));
            reply(lua, answer.and_then(|a| serde_json::from_slice(&a).map_err(|e| e.to_string())))
        })?;
        let encode = lua.create_function(|lua, v: Value| match to_json(&v, 0) {
            Ok(v) => Ok((true, lua.create_string(v.to_string())?)),
            Err(e) => Ok((false, lua.create_string(e)?)),
        })?;
        let decode = lua.create_function(|lua, s: LuaString| {
            let value = serde_json::from_slice(&s.as_bytes()).map_err(|e| format!("not JSON: {e}"));
            reply(lua, value)
        })?;
        let feed = lua.create_function(|lua, s: LuaString| reply(lua, crate::feed::parse(&s.to_string_lossy())))?;
        let base = lua.create_function(|lua, (what, sql, lists): (String, Option<String>, Option<Table>)| {
            let sql = sql.unwrap_or_default();
            reply(lua, lists_of(lists).and_then(|l| crate::base::call(&what, &sql, &l, i64::MAX)))
        })?;
        let prelude = lua.load(include_str!("prelude.lua")).set_name("=launcher").into_function()?;
        let dispatch = prelude.call((ask, &load, encode, decode, feed, base, crate::names::ALL.to_vec()))?;
        Ok(Engine { lua, dispatch })
    }

    pub fn load(&self, file: &str, source: &str, settings: &Json) -> Result<(), Fault> {
        let settings = from_json(&self.lua, settings, false).map_err(fault)?;
        self.lua.globals().set("settings", settings).map_err(fault)?;
        let chunk = self.lua.load(source).set_name(format!("@{file}")).set_mode(ChunkMode::Text);
        chunk.exec().map_err(fault)
    }

    pub fn call(&self, kind: &str, name: &str, args: &[Json]) -> Result<Json, Fault> {
        let mut values = vec![kind, name].into_iter().map(|s| self.lua.create_string(s).map(Value::String)).collect::<Result<Vec<_>, _>>();
        if let Ok(v) = &mut values {
            for a in args {
                v.push(from_json(&self.lua, a, false).map_err(fault)?);
            }
        }
        let value: Value = self.dispatch.call(MultiValue::from_vec(values.map_err(fault)?)).map_err(fault)?;
        to_json(&value, 0).map_err(Fault::Error)
    }

    #[cfg(feature = "testing")]
    pub fn native(&self, f: super::Native) {
        let f = self.lua.create_function(move |_, (n, a): (String, String)| Ok(f(&n, &a))).unwrap();
        self.lua.globals().set("attack", f).unwrap();
    }
}

/// What prelude.lua gets from the functions above: true and a value, or false and the error as text. It makes a Lua error of the second,
/// with the place in the plugin's own file.
fn reply(lua: &Lua, result: Result<Json, String>) -> mlua::Result<(bool, Value)> {
    Ok(match result {
        Ok(value) => (true, from_json(lua, &value, false)?),
        Err(text) => (false, Value::String(lua.create_string(text)?)),
    })
}

/// Lists of values for an SQL statement. `nil` leaves a hole in a table, and that is NULL.
fn lists_of(lists: Option<Table>) -> Result<Vec<Values>, String> {
    let one = |list: Value| {
        let Value::Table(t) = list else { return Err(format!("the values must be in a table, not a {}", list.type_name())) };
        let mut all = vec![];
        for pair in t.pairs::<Value, Value>() {
            let (k, v) = pair.map_err(|e| e.to_string())?;
            let Value::Integer(i @ 1..=PLACES) = k else { return Err("the values must be a list, in the order of the “?”".into()) };
            all.resize(all.len().max(i as usize), Json::Null);
            all[i as usize - 1] = to_json(&v, 0)?;
        }
        Ok(Values { list: all, open: true })
    };
    lists.iter().flat_map(Table::sequence_values::<Value>).map(|l| l.map_err(|e| e.to_string()).and_then(one)).collect()
}

fn to_json(v: &Value, depth: usize) -> Result<Json, String> {
    if depth > 64 {
        return Err("this table is nested too deeply, or contains itself".into());
    }
    Ok(match v {
        Value::Nil => Json::Null,
        v if v.is_null() => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => (*i).into(),
        // 3.0 is 3, as in JavaScript.
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
        Value::Number(n) => (*n).into(),
        Value::String(s) => Json::String(s.to_string_lossy()),
        Value::Table(t) => {
            let length = t.raw_len();
            let mut object = serde_json::Map::new();
            for pair in t.pairs::<Value, Value>() {
                let (k, v) = pair.map_err(|e| e.to_string())?;
                match k {
                    Value::Integer(i) if i >= 1 && i as usize <= length => {}
                    Value::Integer(i) => drop(object.insert(i.to_string(), to_json(&v, depth + 1)?)),
                    Value::String(s) => drop(object.insert(s.to_string_lossy(), to_json(&v, depth + 1)?)),
                    k => return Err(format!("a table with a {} as key can't be stored or sent", k.type_name())),
                }
            }
            if length == 0 {
                return Ok(Json::Object(object));
            }
            if !object.is_empty() {
                return Err("a table can be a list or have named fields, not both, when it is stored or sent".into());
            }
            let list = (1..=length).map(|i| t.raw_get::<Value>(i).map_err(|e| e.to_string()).and_then(|v| to_json(&v, depth + 1)));
            Json::Array(list.collect::<Result<_, _>>()?)
        }
        v => return Err(format!("a {} can't be stored or sent", v.type_name())),
    })
}

/// JSON null is nil, but `null` inside a list, because nil would end the list there.
fn from_json(lua: &Lua, v: &Json, in_list: bool) -> mlua::Result<Value> {
    Ok(match v {
        Json::Null if in_list => Value::NULL,
        Json::Null => Value::Nil,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Number(n) => n.as_i64().map_or_else(|| Value::Number(n.as_f64().unwrap_or(0.0)), Value::Integer),
        Json::String(s) => Value::String(lua.create_string(s)?),
        Json::Array(a) => {
            let t = lua.create_table_with_capacity(a.len(), 0)?;
            for (i, v) in a.iter().enumerate() {
                t.raw_set(i + 1, from_json(lua, v, true)?)?;
            }
            Value::Table(t)
        }
        Json::Object(o) => {
            let t = lua.create_table_with_capacity(0, o.len())?;
            for (k, v) in o {
                t.raw_set(k.as_str(), from_json(lua, v, false)?)?;
            }
            Value::Table(t)
        }
    })
}
