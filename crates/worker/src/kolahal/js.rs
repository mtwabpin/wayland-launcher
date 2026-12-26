//! JavaScript as Kolahal's plugins know it. The limits are those of every plugin: see `crate::js::bare`.
use super::values::{LARGE, MOST, weigh};
use super::{Fault, Given, Native, globals};
use crate::js::{bare, eval, fault};
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Persistent, Runtime, Value};
use serde_json::Value as Json;

pub struct State {
    /// Runs the plugin's function, and calls those of `tty.screen`. They must not outlive the runtime, so `drop` takes them out first.
    parts: Option<Persistent<Function<'static>>>,
    context: Context,
    _runtime: Runtime,
}

fn compile<'js>(ctx: Ctx<'js>, source: String, file: String) -> rquickjs::Result<Value<'js>> {
    eval(&ctx, &source, &file)
}

impl State {
    pub fn new(mem: usize, native: Native, given: &Given, options: &Json) -> Result<State, Fault> {
        let (runtime, context) = bare(mem).map_err(|e| Fault::Error(e.to_string()))?;
        let parts = context.with(|ctx| {
            let make = || {
                let call = Function::new(ctx.clone(), move |ctx: Ctx, name: String, args: String| {
                    // Parsed, it takes much more room, and that isn't counted by the language.
                    let args = if weigh(args.as_bytes()) > MOST { Err(LARGE.to_string()) } else { Ok(args) };
                    let args = args.map(|a| serde_json::from_str::<Vec<Json>>(&a).unwrap_or_default());
                    args.and_then(|a| native(&name, &a)).map(|v| v.to_string()).map_err(|e| Exception::throw_message(&ctx, &e))
                })?;
                let compile = Function::new(ctx.clone(), compile)?;
                for (name, value) in globals(given, options) {
                    ctx.globals().set(name, ctx.json_parse(value.to_string())?)?;
                }
                let prelude: Function = eval(&ctx, include_str!("prelude.js"), "launcher")?;
                let parts: Function = prelude.call((call, compile))?;
                rquickjs::Result::Ok(Persistent::save(&ctx, parts))
            };
            make().catch(&ctx).map_err(fault)
        })?;
        Ok(State { parts: Some(parts), context, _runtime: runtime })
    }

    fn part(
        &self,
        name: &str,
        args: impl for<'js> FnOnce(&Ctx<'js>) -> rquickjs::Result<Vec<Value<'js>>>,
    ) -> Result<Option<String>, Fault> {
        self.context.with(|ctx| {
            let run = || {
                let parts = self.parts.clone().ok_or(rquickjs::Error::Unknown)?.restore(&ctx)?;
                let mut value: Value = parts.call((name, args(&ctx)?))?;
                // Everything it can wait for is already there.
                if let Some(promise) = value.as_promise() {
                    value = promise.finish()?;
                }
                value.as_string().map(|s| s.to_string()).transpose()
            };
            let result = run().catch(&ctx).map_err(fault);
            // What it left behind without waiting for it. One that fails doesn't stop the others.
            while ctx.drain_jobs().is_err() {}
            result
        })
    }

    /// What the plugin returned, as one line.
    pub fn run(&self, file: &str, source: &str) -> Result<Option<String>, Fault> {
        // Without a new line in front, so that errors name the right one.
        let source = format!("(async function () {{{}\n}})", source.trim_start_matches('\u{feff}'));
        self.part("run", |ctx| Ok(vec![eval(ctx, &source, file)?]))
    }

    pub fn on(&self, name: &str, args: &[Json]) -> Result<bool, Fault> {
        let args = Json::from(args.to_vec()).to_string();
        let said = self.part("screen", |ctx| Ok(vec![rquickjs::String::from_str(ctx.clone(), name)?.into(), ctx.json_parse(args)?]))?;
        Ok(said.as_deref() != Some("close"))
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let parts = self.parts.take();
        self.context.with(|ctx| drop(parts.map(|p| p.restore(&ctx))));
    }
}
