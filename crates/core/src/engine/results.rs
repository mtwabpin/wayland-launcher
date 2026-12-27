//! Which results show up, and in which order: `hide` and `order` of the settings.
use super::{Item, Shared};
use crate::config::{Config, RESULTS};
use crate::{Choice, Kind, parse};
use std::cmp::Reverse;
use std::sync::Arc;

/// From here on a score says that somebody means exactly this: a sum, a command or an app whose name was typed in full, a question.
const FULL: i32 = 1500;

/// What the settings say about the results for one text.
pub(super) struct Shown<'a> {
    shared: &'a Shared,
    config: Arc<Config>,
    /// Nothing is hidden and nothing comes first, or nothing is typed.
    plain: bool,
    /// Runs the command that was typed, with something behind it: “find holiday”. What it finds is wanted, whatever is hidden.
    asked_for: Option<usize>,
}

impl Shared {
    pub(super) fn shown(&self, text: &str) -> Shown<'_> {
        let config = self.config.lock().unwrap().clone();
        let plain = text.trim().is_empty() || (config.window.hide.is_empty() && config.window.order.is_empty());
        let (word, _) = parse::first_word(text);
        let more = !plain && text.trim_start().len() > word.len() && !config.aliases.contains_key(word);
        let runs = if more { self.commands.lock().unwrap().by_name.get(word).copied() } else { None };
        // Enter runs the command of a plugin or of the web, and the row for that is there.
        let asked_for = runs.filter(|&i| self.finds[i].0.len() < 2 && !self.finds[i].1);
        Shown { shared: self, config, plain, asked_for }
    }

    /// A command that a plugin runs belongs to the plugins.
    fn of_plugins(&self, item: &Item) -> bool {
        let runs = |name| self.commands.lock().unwrap().by_name.get(name).is_some_and(|&i| self.finds[i].1);
        item.id.strip_prefix("command:").is_some_and(runs)
    }
}

impl Shown<'_> {
    fn hides(&self, kind: &str) -> bool {
        self.config.window.hide.iter().any(|h| h == kind)
    }

    /// Whether provider number `i` has anything that could show up.
    pub fn asks(&self, i: usize) -> bool {
        let finds = self.shared.finds[i].0;
        self.plain || self.asked_for == Some(i) || finds.is_empty() || !finds.iter().all(|kind| self.hides(kind))
    }

    /// Which of `RESULTS` this is, from provider number `i`. None: a sum, a date, a wallpaper, which nothing hides.
    fn kind(&self, i: usize, item: &Item) -> Option<&'static str> {
        let kind = match (item.kind, self.shared.finds[i].0) {
            (Kind::App, _) => "apps",
            (Kind::Window, _) => "windows",
            (Kind::File, _) => "files",
            (Kind::Web, _) => "web",
            (Kind::Plugin, _) => "plugins",
            // “No file has this in its name” goes with the files.
            (Kind::Command, [only]) => only,
            (Kind::Command, _) if self.shared.of_plugins(item) => "plugins",
            (Kind::Command, _) => "commands",
            _ => return None,
        };
        debug_assert!(RESULTS.contains(&kind));
        Some(kind)
    }

    /// All results of all providers, the best first. Equal ones keep the order of the providers.
    pub fn arrange(&self, by_provider: &[Vec<Item>]) -> Vec<Item> {
        if self.plain {
            let mut items: Vec<Item> = by_provider.iter().flatten().cloned().collect();
            items.sort_by_key(|item| Reverse(item.score));
            return items;
        }
        let order = &self.config.window.order;
        let mut items: Vec<(usize, &Item)> = vec![];
        for (i, item) in by_provider.iter().enumerate().flat_map(|(i, items)| items.iter().map(move |item| (i, item))) {
            let kind = self.kind(i, item);
            let full = item.score >= FULL;
            if kind.is_some_and(|k| self.hides(k)) && self.asked_for != Some(i) && !(full && item.kind == Kind::Command) {
                continue;
            }
            // What fits only somehow doesn't come before what fits: then nothing would be chosen.
            let first = order.iter().position(|k| Some(k.as_str()) == kind).filter(|_| item.choice != Choice::ByHand);
            let place = match item.score {
                _ if full => 0,
                ..0 => usize::MAX,
                _ => 1 + first.unwrap_or(order.len()),
            };
            items.push((place, item));
        }
        items.sort_by_key(|(place, item)| (*place, Reverse(item.score)));
        items.into_iter().map(|(_, item)| item.clone()).collect()
    }
}

#[cfg(test)]
mod tests;
