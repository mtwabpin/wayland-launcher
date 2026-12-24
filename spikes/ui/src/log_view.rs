//! A log with lines of different kinds and heights, the same on every run.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, FontWeight, HighlightStyle, SharedString, StyledText, div, px, relative, rgb};
use std::ops::Range;

pub const ACCENT: u32 = 0x8ec07c;
const INFO: u32 = 0x83a598;
const WARN: u32 = 0xfabd2f;
const ERROR: u32 = 0xfb4934;

pub struct Entry {
    command: SharedString,
    time: SharedString,
    body: Body,
}

enum Body {
    Text(SharedString),
    /// Shell output with colored parts.
    Output(SharedString, Vec<(Range<usize>, u32)>),
    Big(SharedString),
    Meter(SharedString, f32),
}

const WORDS: &str = "rain from two o'clock heaviest around six take an umbrella the kitchen measurements are in the shared \
folder and the plan says to try the dunes wallpaper at sunset before writing the outline for the talk";

pub fn entry(i: usize) -> Entry {
    let time = format!("{:02}:{:02}", (i / 60) % 24, i % 60).into();
    let make = |command: String, body| Entry { command: command.into(), time, body };
    match i % 7 {
        0 => make(format!("{} * 1.21", i + 18), Body::Big(format!("{:.2}", (i + 18) as f32 * 1.21).into())),
        1 | 4 => {
            // 1 to 5 lines once wrapped.
            let words: Vec<_> = WORDS.split(' ').cycle().skip(i % 31).take(8 + i * 13 % 60).collect();
            make(format!("note {i}"), Body::Text(words.join(" ").into()))
        }
        2 | 5 => {
            let mut text = String::new();
            let mut marks = Vec::new();
            for line in 0..1 + i % 5 {
                if line > 0 {
                    text.push('\n');
                }
                let (word, color) = [("modified", WARN), ("new file", ACCENT), ("deleted", ERROR), ("renamed", INFO)][(i + line) % 4];
                let start = text.len();
                text.push_str(word);
                marks.push((start..text.len(), color));
                text.push_str(&format!("   crates/core/src/part_{}.rs", i * 7 + line));
            }
            make("$ git status".into(), Body::Output(text.into(), marks))
        }
        3 => make(
            format!("timer {}m tea", i % 50 + 1),
            Body::Meter(format!("{}:{:02} left", i % 50, i % 60).into(), (i % 100) as f32 / 100.),
        ),
        _ => make("weather".into(), Body::Text("Rain from 14:00, heaviest around 18:00. Take an umbrella. ☂ 7 °C".into())),
    }
}

impl Entry {
    pub fn typed(command: SharedString) -> Self {
        Self { command, time: "now".into(), body: Body::Text("You typed this. The real launcher would run it.".into()) }
    }

    pub fn render(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let dim = theme.muted_foreground;
        let head = div()
            .flex()
            .gap(px(10.))
            .font_family(mono.clone())
            .text_size(px(14.))
            .text_color(dim)
            .child(div().text_color(rgb(ACCENT)).child("›"))
            .child(div().flex_1().child(self.command.clone()))
            .child(self.time.clone());
        let body = div().pt(px(4.)).pl(px(18.));
        let body = match &self.body {
            Body::Text(text) => body.child(text.clone()),
            Body::Output(text, marks) => body.font_family(mono).text_size(px(14.)).child(StyledText::new(text.clone()).with_highlights(
                marks.iter().map(|(range, color)| {
                    (
                        range.clone(),
                        HighlightStyle { color: Some(rgb(*color).into()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() },
                    )
                }),
            )),
            Body::Big(text) => body.font_family(mono).text_size(px(26.)).line_height(relative(1.2)).child(text.clone()),
            Body::Meter(text, part) => body.child(text.clone()).child(
                div()
                    .mt(px(6.))
                    .h(px(8.))
                    .w(px(360.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(theme.secondary)
                    .child(div().h_full().w(relative(*part)).bg(rgb(ACCENT))),
            ),
        };
        div().w_full().px(px(18.)).child(div().py(px(12.)).border_t_1().border_color(theme.border).child(head).child(body))
    }
}
