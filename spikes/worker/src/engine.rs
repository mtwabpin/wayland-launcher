//! The two script engines, with the same three functions: log(text), read_file(path), now().
use crate::{now_ns, proto};
use std::sync::atomic::{AtomicU64, Ordering};

static DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);

pub fn start_clock(limit_ms: u64) {
    let now = now_ns();
    proto::SCRIPT_START.store(now, Ordering::Relaxed);
    DEADLINE.store(now + limit_ms * 1_000_000, Ordering::Relaxed);
}

/// Called by both engines every few thousand steps. It ends the process instead of raising an error,
/// because a script can catch an error and carry on.
fn check_time() {
    if now_ns() > DEADLINE.load(Ordering::Relaxed) {
        proto::finish(proto::DONE_TIMEOUT, b"time limit");
    }
}

/// Waiting for the host counts too, and neither engine sees it.
fn ask(kind: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    let answer = proto::ask(kind, body);
    check_time();
    answer
}

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    ask(proto::READ_FILE, path.as_bytes())
}

fn now() -> Result<f64, String> {
    let b = ask(proto::NOW, &[])?;
    Ok(f64::from_le_bytes(b.try_into().map_err(|_| "bad answer")?))
}

pub enum Engine {
    Lua(mlua::Lua),
    Js(rquickjs::Runtime, rquickjs::Context),
}

impl Engine {
    pub fn new(lang: &str, mem: usize) -> Result<Engine, String> {
        match lang {
            "lua" => lua(mem).map(Engine::Lua).map_err(|e| e.to_string()),
            "js" => js(mem).map(|(r, c)| Engine::Js(r, c)).map_err(|e| e.to_string()),
            _ => Err(format!("unknown language {lang}")),
        }
    }

    pub fn run(&self, script: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            Engine::Lua(lua) => {
                let chunk = lua.load(script).set_name("=main").set_mode(mlua::chunk::ChunkMode::Text);
                let value: mlua::Value = chunk.eval().map_err(|e| e.to_string())?;
                Ok(value.to_string().map_err(|e| e.to_string())?.into_bytes())
            }
            Engine::Js(_, ctx) => ctx.with(|ctx| {
                let text = |v: rquickjs::Value| -> Option<String> {
                    v.get::<rquickjs::Coerced<String>>().ok().map(|s| s.0)
                };
                let value: rquickjs::Result<rquickjs::Value> = ctx.eval(script);
                let result = match value {
                    Ok(v) => Ok(text(v).unwrap_or_default().into_bytes()),
                    Err(rquickjs::Error::Exception) => {
                        let e = ctx.catch();
                        // With no memory left, QuickJS cannot build an error object and throws null.
                        let null = e.is_null();
                        let text = if null { Some("null (out of memory?)".into()) } else { text(e) };
                        Err(text.unwrap_or_else(|| "error without text".into()))
                    }
                    Err(e) => Err(e.to_string()),
                };
                // Promise callbacks. One that fails does not stop the others.
                while ctx.drain_jobs().is_err() {}
                result
            }),
        }
    }
}

fn lua(mem: usize) -> mlua::Result<mlua::Lua> {
    use mlua::{Error, HookTriggers, Lua, LuaOptions, LuaString, StdLib, Table, Value, VmState};
    // No io, os, package or debug.
    let libs = StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH;
    let lua = Lua::new_with(libs, LuaOptions::default())?;
    lua.set_memory_limit(mem)?;
    let g = lua.globals();
    g.set("log", lua.create_function(|_, s: LuaString| {
        proto::send(proto::LOG, &[&s.as_bytes()]).map_err(Error::runtime)
    })?)?;
    g.set("read_file", lua.create_function(|lua, p: String| {
        lua.create_string(read_file(&p).map_err(Error::runtime)?)
    })?)?;
    g.set("now", lua.create_function(|_, ()| now().map_err(Error::runtime))?)?;
    // The originals write to standard output, which is closed: seccomp would kill the worker for it.
    g.set("print", lua.create_function(|_, values: mlua::Variadic<Value>| {
        let parts = values.iter().map(Value::to_string).collect::<mlua::Result<Vec<_>>>()?;
        proto::send(proto::LOG, &[parts.join("\t").as_bytes()]).map_err(Error::runtime)
    })?)?;
    g.set("warn", Value::Nil)?;
    // The base library opens files with these two, and `load` accepts bytecode, which can corrupt memory.
    g.set("dofile", Value::Nil)?;
    g.set("loadfile", Value::Nil)?;
    g.set("load", lua.create_function(
        |lua, (s, name, _mode, env): (LuaString, Option<String>, Value, Option<Table>)| {
            let source = s.as_bytes();
            let mut c = lua.load(&*source).set_mode(mlua::chunk::ChunkMode::Text);
            c = c.set_name(name.unwrap_or_else(|| "=load".into()));
            if let Some(env) = env {
                c = c.set_environment(env);
            }
            Ok(match c.into_function() {
                Ok(f) => (Value::Function(f), Value::Nil),
                Err(e) => (Value::Nil, Value::String(lua.create_string(e.to_string())?)),
            })
        },
    )?)?;
    #[cfg(feature = "hostile")]
    g.set("attack", lua.create_function(|_, (n, a): (String, String)| {
        Ok(crate::attacks::run(&n, &a))
    })?)?;
    // The global hook also covers coroutines.
    lua.set_global_hook(HookTriggers::new().every_nth_instruction(10_000), |_, _| {
        check_time();
        Ok(VmState::Continue)
    })?;
    Ok(lua)
}

fn js(mem: usize) -> rquickjs::Result<(rquickjs::Runtime, rquickjs::Context)> {
    use rquickjs::{Coerced, Context, Ctx, Exception, Function, Runtime};
    let rt = Runtime::new()?;
    rt.set_memory_limit(mem);
    rt.set_max_stack_size(512 * 1024);
    rt.set_interrupt_handler(Some(Box::new(|| {
        check_time();
        false
    })));
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| {
        let g = ctx.globals();
        g.set("log", Function::new(ctx.clone(), |ctx: Ctx, s: Coerced<String>| {
            proto::send(proto::LOG, &[s.0.as_bytes()])
                .map_err(|e| Exception::throw_message(&ctx, &e))
        })?)?;
        g.set("read_file", Function::new(ctx.clone(), |ctx: Ctx, p: String| {
            read_file(&p)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .map_err(|e| Exception::throw_message(&ctx, &e))
        })?)?;
        g.set("now", Function::new(ctx.clone(), |ctx: Ctx| {
            now().map_err(|e| Exception::throw_message(&ctx, &e))
        })?)?;
        #[cfg(feature = "hostile")]
        g.set("attack", Function::new(ctx.clone(), |n: String, a: String| {
            crate::attacks::run(&n, &a)
        })?)?;
        rquickjs::Result::Ok(())
    })?;
    Ok((rt, ctx))
}
