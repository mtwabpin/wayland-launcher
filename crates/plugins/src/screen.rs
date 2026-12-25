//! Where a run writes. Not every run has an entry in the log: a timer makes one with its first output, and a search never does.
use crate::page::Open;
use crate::process::Wake;
use launcher_core::{Block, Engine, Line, Output, Source};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Blocks that one run may make.
const BLOCKS: usize = 200;
/// And the lines and rows in them, together. The log keeps them all.
const LINES: usize = 20_000;
/// Changes to the same block reach the window at most this often, however fast a plugin makes them.
const PAUSE: Duration = Duration::from_millis(40);

#[rustfmt::skip]
pub enum Target {
    Entry(Output),
    /// Make an entry when there is something to show.
    Later { engine: Weak<Engine>, input: String, source: Source, private: bool, made: Option<Output> },
    Nowhere,
}

pub struct Screen {
    target: Target,
    /// Stops the run when the user stops the entry.
    wake: Arc<Wake>,
    /// Our block numbers to those of the entry, which may hold blocks of other commands.
    blocks: Vec<usize>,
    /// The last block, while it is made of `log` lines.
    log: Option<usize>,
    /// So far, in all blocks.
    lines: usize,
    changed: BTreeMap<usize, Block>,
    shown: Instant,
    pub page: Option<Open>,
}

impl Screen {
    pub fn new(target: Target, wake: Arc<Wake>) -> Screen {
        if let Target::Entry(out) = &target {
            let wake = wake.clone();
            out.on_stop(move || wake.stop());
        }
        Screen { target, wake, blocks: vec![], log: None, lines: 0, changed: BTreeMap::new(), shown: Instant::now(), page: None }
    }

    /// The worker takes long to start.
    pub fn slow(&self) {
        if let Target::Entry(out) = &self.target {
            out.dim("Still starting. The computer is very busy");
        }
    }

    fn output(&mut self) -> Option<&Output> {
        match &mut self.target {
            Target::Entry(out) => Some(out),
            Target::Later { engine, input, source, private, made } => {
                if made.is_none() {
                    let engine = engine.upgrade()?;
                    let out = if *private { engine.private_entry(input, source.clone()) } else { engine.entry(input, source.clone()) };
                    let wake = self.wake.clone();
                    out.on_stop(move || wake.stop());
                    *made = Some(out);
                }
                made.as_ref()
            }
            Target::Nowhere => None,
        }
    }

    fn count(&mut self, lines: usize) -> Result<(), String> {
        self.lines += lines;
        if self.lines > LINES {
            Err(format!("a run can write {LINES} lines to the log at most. Show the part that matters"))
        } else {
            Ok(())
        }
    }

    pub fn block(&mut self, block: Block) -> Result<usize, String> {
        self.count(match &block {
            Block::Text(l) | Block::Output(l) => l.len(),
            Block::Table { rows, .. } => rows.len(),
            Block::List(items) => items.len(),
            _ => 1,
        })?;
        if self.blocks.len() >= BLOCKS {
            return Err(format!("a run can make {BLOCKS} blocks in the log. Change one with set(), or use a table or list"));
        }
        self.flush();
        self.log = None;
        let out = self.output().ok_or("only a command, timer or event can write to the log")?;
        let number = out.block(block);
        self.blocks.push(number);
        Ok(self.blocks.len() - 1)
    }
    pub fn set(&mut self, number: usize, block: Block) -> Result<(), String> {
        let real = *self.blocks.get(number).ok_or("there is no such block")?;
        self.changed.insert(real, block);
        self.soon();
        Ok(())
    }
    /// False: there is no log to write to.
    pub fn log(&mut self, lines: Vec<Line>) -> Result<bool, String> {
        if let Some(number) = self.log
            && let Some(out) = self.output().cloned()
        {
            self.count(lines.len())?;
            out.append(number, lines);
            return Ok(true);
        }
        if self.output().is_none() {
            return Ok(false);
        }
        let n = self.block(Block::Text(lines))?;
        self.log = Some(self.blocks[n]);
        Ok(true)
    }

    /// Something changed. Show it now, or a little later when the last change was just shown.
    pub fn soon(&mut self) {
        if self.shown.elapsed() >= PAUSE {
            self.flush();
        }
    }
    /// When changes that wait must be shown.
    pub fn due(&self) -> Option<Instant> {
        let waits = !self.changed.is_empty() || self.page.as_ref().is_some_and(Open::changed);
        waits.then(|| self.shown + PAUSE)
    }
    /// Another place for what comes next.
    pub fn write_to(&mut self, target: Target) {
        self.flush();
        (self.target, self.log, self.lines) = (target, None, 0);
        self.blocks.clear();
    }
    pub fn flush(&mut self) {
        if let Some(page) = self.page.as_mut().filter(|p| p.changed()) {
            page.flush();
            self.shown = Instant::now();
        }
        if self.changed.is_empty() {
            return; // Without this a run that shows nothing would make an entry.
        }
        let changed = std::mem::take(&mut self.changed);
        if let Some(out) = self.output().cloned() {
            changed.into_iter().for_each(|(n, b)| out.set(n, b));
            self.shown = Instant::now();
        }
    }

    /// Whether a run without an entry has made one.
    pub fn made(&self) -> bool {
        matches!(self.target, Target::Later { made: Some(_), .. })
    }

    /// The end of a run that made its own entry. `error` makes one if there is none.
    pub fn finish(&mut self, error: Option<String>) {
        self.flush();
        if error.is_some() {
            self.output();
        }
        if let Target::Later { engine, made, .. } = &mut self.target
            && let (Some(engine), Some(out)) = (engine.upgrade(), made.take())
        {
            engine.finish(&out, error.map_or(Ok(()), Err));
            (self.log, self.lines) = (None, 0);
            self.blocks.clear();
        }
    }
}
