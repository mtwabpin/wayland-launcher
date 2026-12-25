//! JavaScript, with QuickJS: runs the plugin's file and calls its handlers, within limits for memory and time. What a script finds is made
//! in prelude.js.
use super::{Fault, check_time, request};
use crate::base::Values;
use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, CaughtError, Coerced, Context, Ctx, Exception, Function, Persistent, Runtime};
use serde_json::Value as Json;

/// Number.MAX_SAFE_INTEGER: larger whole numbers lose their last digits.
const SAFE: i64 = (1 << 53) - 1;

pub struct Engine {
    // It must not outlive the runtime (see `Persistent`), so `drop` below takes it out and frees it first. For that it is an `Option`.
    dispatch: Option<Persistent<Function<'static>>>,
    context: Context,
    _runtime: Runtime,
}

pub fn eval<'js, T: rquickjs::FromJs<'js>>(ctx: &Ctx<'js>, source: &str, file: &str) -> rquickjs::Result<T> {
    let mut options = EvalOptions::default();
    options.filename = Some(file.into());
    ctx.eval_with_options(source, options)
}

pub fn fault(e: CaughtError) -> Fault {
    match e {
        CaughtError::Exception(e) => {
            let (text, stack) = (e.message().unwrap_or_default(), e.stack().unwrap_or_default());
            if text == "out of memory" {
                return Fault::Memory;
            }
            let name: String = e.get("name").unwrap_or_default();
            let text = if name.is_empty() || name == "Error" { text } else { format!("{name}: {text}") };
            // "at f (main.js:3:5)", without our own lines.
            let place = stack.lines().filter_map(|l| {
                let inside = l.rsplit(['(', ' ']).next()?.trim_end_matches(')');
                let mut parts = inside.rsplitn(3, ':');
                let (_column, line, file) = (parts.next()?, parts.next()?, parts.next()?);
                (file != "launcher").then(|| format!("{file}:{line}: "))
            });
            Fault::Error(place.into_iter().next().unwrap_or_default() + &text)
        }
        // With no memory left, QuickJS cannot build an error object and throws null.
        CaughtError::Value(v) if v.is_null() => Fault::Memory,
        CaughtError::Value(v) => Fault::Error(v.get::<Coerced<String>>().map_or_else(|_| "an error without text".into(), |s| s.0)),
        CaughtError::Error(e) => Fault::Error(e.to_string()),
    }
}

/// A JavaScript with all limits. Whatever runs scripts starts from this, so there is one place for them.
pub fn bare(mem: usize) -> rquickjs::Result<(Runtime, Context)> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(mem);
    runtime.set_max_stack_size(512 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(|| {
        check_time();
        false
    })));
    let context = Context::full(&runtime)?;
    Ok((runtime, context))
}

impl Engine {
    pub fn new(mem: usize) -> rquickjs::Result<Engine> {
        let (runtime, context) = bare(mem)?;
        let dispatch = context.with(|ctx| {
            let ask = Function::new(ctx.clone(), |ctx: Ctx, body: String| {
                let answer = request(body.as_bytes()).map_err(|e| Exception::throw_message(&ctx, &e))?;
                String::from_utf8(answer).map_err(|_| Exception::throw_message(&ctx, "the answer isn't text"))
            })?;
            let evaluate = Function::new(ctx.clone(), evaluate_in)?;
            let feed = Function::new(ctx.clone(), |ctx: Ctx, text: String| {
                crate::feed::parse(&text).map(|v| v.to_string()).map_err(|e| Exception::throw_message(&ctx, &e))
            })?;
            let base = Function::new(ctx.clone(), |ctx: Ctx, what: String, sql: String, lists: String| {
                let lists = serde_json::from_str::<Vec<Vec<Json>>>(&lists).map_err(|_| "the values must be a list".to_string());
                let lists = lists.map(|all| all.into_iter().map(|list| Values { list, open: false }).collect::<Vec<_>>());
                let done = lists.and_then(|l| crate::base::call(&what, &sql, &l, SAFE));
                done.map(|v| v.to_string()).map_err(|e| Exception::throw_message(&ctx, &e))
            })?;
            let prelude: Function = eval(&ctx, include_str!("prelude.js"), "launcher")?;
            let dispatch: Function = prelude.call((ask, evaluate, feed, base, crate::names::ALL.to_vec()))?;
            rquickjs::Result::Ok(Persistent::save(&ctx, dispatch))
        })?;
        Ok(Engine { dispatch: Some(dispatch), context, _runtime: runtime })
    }

    pub fn load(&self, file: &str, source: &str, settings: &Json) -> Result<(), Fault> {
        self.context.with(|ctx| {
            let run = || {
                ctx.globals().set("settings", ctx.json_parse(settings.to_string())?)?;
                eval::<rquickjs::Value>(&ctx, source, file)?;
                rquickjs::Result::Ok(())
            };
            let result = run().catch(&ctx).map_err(fault);
            while ctx.drain_jobs().is_err() {}
            result
        })
    }

    pub fn call(&self, kind: &str, name: &str, args: &[Json]) -> Result<Json, Fault> {
        self.context.with(|ctx| {
            let run = || {
                let dispatch = self.dispatch.clone().expect("set at the start").restore(&ctx)?;
                let args = serde_json::to_string(args).expect("JSON");
                let mut value: rquickjs::Value = dispatch.call((kind, name, args))?;
                // An async function. Everything it can wait for is already there.
                if let Some(promise) = value.as_promise() {
                    value = promise.finish()?;
                }
                ctx.json_stringify(value)?.map(|s| s.to_string()).transpose()
            };
            let result = run().catch(&ctx).map_err(fault);
            // Promise callbacks. One that fails does not stop the others.
            while ctx.drain_jobs().is_err() {}
            let text = result?.unwrap_or_else(|| "null".into());
            serde_json::from_str(&text).map_err(|e| Fault::Error(e.to_string()))
        })
    }

    #[cfg(feature = "testing")]
    pub fn native(&self, f: super::Native) {
        self.context.with(|ctx| {
            let f = Function::new(ctx.clone(), move |n: String, a: String| f(&n, &a)).unwrap();
            ctx.globals().set("attack", f).unwrap();
        });
    }
}

fn evaluate_in<'js>(ctx: Ctx<'js>, source: String, file: String) -> rquickjs::Result<Function<'js>> {
    eval(&ctx, &source, &file)
}

impl Drop for Engine {
    fn drop(&mut self) {
        let dispatch = self.dispatch.take();
        self.context.with(|ctx| drop(dispatch.map(|d| d.restore(&ctx))));
    }
}
