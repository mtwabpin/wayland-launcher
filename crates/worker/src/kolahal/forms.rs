//! Kolahal's forms: the values that a tap needs before it runs. There it is a sheet from the bottom of the screen, here a page of its own.
use super::cards::{Action, View};
use super::clock;
use super::marks::plain;
use super::values::{items, number, some, text};
use serde_json::{Map, Value, json};

const FIELDS: usize = 6;
/// The id of the form's card.
pub const CARD: &str = "form";

#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub title: String,
    pub button: String,
    pub danger: bool,
    pub fields: Vec<Field>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    name: String,
    label: String,
    optional: bool,
    default: Option<Value>,
    start: Value,
    hint: String,
    kind: Kind,
}
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Text {
        most: usize,
        not: Vec<String>,
    },
    Number {
        min: Option<f64>,
        max: Option<f64>,
        decimals: usize,
        unit: String,
    },
    Date {
        min: Value,
        max: Value,
    },
    Time,
    /// What the plugin gets, and what the user sees.
    Choice(Vec<(Value, String)>),
    Switch,
    App,
}

/// For comparing: “haircut ” is “Haircut”.
fn same(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}
fn cut(v: &Value, most: usize) -> String {
    plain(&text(v)).replace('\n', " ").trim().chars().take(most).collect()
}

/// What stands in the field while nothing is chosen. A choice of the plugin with the same name would mean that one.
fn open(all: &[(Value, String)]) -> &'static str {
    if all.iter().any(|c| c.1 == "–") { "" } else { "–" }
}

impl Form {
    pub fn read(action: &Action) -> Result<Form, String> {
        let f = action.form.as_ref().ok_or("this has no form")?;
        let title = [&cut(&f["title"], 40), &action.label].into_iter().find(|t| !t.is_empty()).cloned().unwrap_or_else(|| "Save".into());
        let given = items(&f["fields"]);
        if given.len() > FIELDS {
            return Err(format!("form: a form has at most {FIELDS} fields"));
        }
        let fields = given.iter().enumerate().map(|(i, f)| Field::read(f).map_err(|e| format!("form: field {}: {e}", i + 1)));
        let button = [cut(&f["button"], 16), "Save".into()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        Ok(Form { title, button, danger: action.danger, fields: fields.collect::<Result<_, _>>()? })
    }

    /// Its only question is a choice, so a click on one answers it.
    pub fn quick(&self) -> Option<Vec<(Value, String)>> {
        match self.fields.as_slice() {
            [Field { kind: Kind::Choice(all), .. }] => Some(all.clone()),
            _ => None,
        }
    }
    /// The values for a click on a choice.
    pub fn chosen(&self, number: usize) -> Option<Value> {
        let (value, _) = self.quick()?.get(number)?.clone();
        Some(json!({ self.fields[0].name.clone(): value }))
    }

    /// `typed`: what the user wrote before, by name. `problems`: what was wrong with it, by name, or without one for all of it.
    pub fn view(&self, typed: &Value, problems: &[(String, String)]) -> View {
        // Its cards aren't those of the page before: the focus must not stay where it was, on a button that sends the form.
        let mut view = View { title: self.title.clone(), under: format!("{CARD}-"), ..View::default() };
        let about = |name: &str| problems.iter().find(|p| p.0 == name).map(|p| p.1.as_str());
        // One that belongs to a field is shown there. A form that is only a list of choices has no place for it.
        let other = problems.iter().filter(|p| self.quick().is_some() || !self.fields.iter().any(|f| f.name == p.0));
        let said: Vec<&str> = other.take(8).map(|p| p.1.as_str()).collect();
        if !said.is_empty() {
            view.put("", json!({ "text": said.join("\n"), "tone": "error" }));
        }
        if let Some(all) = self.quick() {
            let start = &self.fields[0].start;
            let row = |(i, (value, label)): (usize, &(Value, String))| {
                let note = if value == start { "now" } else { "" };
                json!({ "id": format!("choice{i}"), "title": label, "note": note })
            };
            view.put(&self.fields[0].label, json!({ "list": all.iter().enumerate().map(row).collect::<Vec<_>>() }));
        } else if self.fields.is_empty() {
            view.buttons.push(json!({ "id": "save", "label": self.button, "tone": if self.danger { "error" } else { "accent" } }));
        } else {
            let fields: Vec<Value> = self.fields.iter().map(|f| f.show(some(&typed[&f.name]), about(&f.name))).collect();
            view.put("", json!({ "form": fields, "submit": self.button, "tone": if self.danger { "error" } else { "normal" } }));
            if let Some(card) = view.cards.last_mut() {
                card["id"] = CARD.into();
            }
        }
        view.back("Cancel");
        view
    }

    /// What the plugin gets, or what is wrong, by field.
    pub fn check(&self, typed: &Value, now: i64) -> Result<Value, Vec<(String, String)>> {
        let (mut values, mut wrong) = (Map::new(), vec![]);
        for f in &self.fields {
            match f.check(&typed[&f.name], now) {
                Ok(Some(v)) => drop(values.insert(f.name.clone(), v)),
                Ok(None) => {}
                Err(e) => wrong.push((f.name.clone(), e)),
            }
        }
        if wrong.is_empty() { Ok(values.into()) } else { Err(wrong) }
    }
}

impl Field {
    fn read(f: &Value) -> Result<Field, String> {
        let name = text(&f["name"]);
        let fine = name.len() <= 24 && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        if !fine || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err("name is needed: letters, digits and _".into());
        }
        let limit = |name: &str| number(&f[name]);
        let kind = match f["kind"].as_str().unwrap_or_default() {
            "text" => {
                let most = limit("max").map_or(80, |n| n.clamp(1.0, 200.0) as usize);
                Kind::Text { most, not: items(&f["notIn"]).iter().take(200).map(|t| same(&text(t))).collect() }
            }
            "number" => {
                let decimals = limit("decimals").map_or(0, |n| n.clamp(0.0, 6.0) as usize);
                Kind::Number { min: limit("min"), max: limit("max"), decimals, unit: cut(&f["unit"], 8) }
            }
            "date" => Kind::Date { min: f["min"].clone(), max: f["max"].clone() },
            "time" => Kind::Time,
            "choice" => {
                let one = |c: &Value| {
                    let value = if c.is_object() { c["value"].clone() } else { c.clone() };
                    let label = cut(some(&c["label"]).unwrap_or(&value), 24);
                    (value, label)
                };
                let all: Vec<(Value, String)> = items(&f["choices"]).iter().map(one).collect();
                if !(1..=12).contains(&all.len()) {
                    return Err("choices is needed: 1 to 12 choices".into());
                }
                Kind::Choice(all)
            }
            "switch" => Kind::Switch,
            "app" => Kind::App,
            _ => return Err("kind is needed: text, number, date, time, choice, switch or app".into()),
        };
        let label = cut(&f["label"], 24);
        Ok(Field {
            label: if label.is_empty() { name.clone() } else { label },
            name,
            optional: f["optional"] == true,
            default: some(&f["default"]).cloned(),
            start: f["value"].clone(),
            hint: cut(&f["hint"], 60),
            kind,
        })
    }

    /// The field as the launcher takes it.
    fn show(&self, typed: Option<&Value>, problem: Option<&str>) -> Value {
        let start = typed.unwrap_or(&self.start);
        let mut help = vec![];
        let mut field = match &self.kind {
            Kind::Switch => json!({ "switch": *start == true }),
            Kind::Choice(all) => {
                let chosen = all.iter().find(|c| c.0 == *start || c.1 == text(start)).map(|c| c.1.as_str()).unwrap_or_default();
                let mut options: Vec<&str> = all.iter().map(|c| c.1.as_str()).collect();
                if self.optional || chosen.is_empty() {
                    options.insert(0, open(all));
                }
                json!({ "choice": if chosen.is_empty() { open(all) } else { chosen }, "options": options })
            }
            Kind::Date { .. } => {
                let day = if start == "today" { clock::iso(clock::now() as i64) } else { text(start) };
                // Something that is no date can't be shown in this field, so the user starts again.
                json!({ "date": clock::parse_day(&day).map(clock::iso).unwrap_or_default() })
            }
            Kind::Time => json!({ "text": text(start), "hint": "18:30" }),
            Kind::App => {
                help.push("The name of the app, as the plugin wants it".into());
                json!({ "text": text(start), "hint": self.hint })
            }
            Kind::Number { unit, .. } => {
                help.extend(Some(unit.clone()).filter(|u| !u.is_empty()));
                json!({ "text": text(start), "hint": self.hint })
            }
            Kind::Text { .. } => json!({ "text": text(start), "hint": self.hint }),
        };
        match (&self.default, self.optional) {
            (Some(d), true) => help.push(format!("Without it: {}", self.label_of(d))),
            (None, true) => help.push("Optional".into()),
            _ => {}
        }
        field["id"] = self.name.as_str().into();
        field["label"] = self.label.as_str().into();
        field["help"] = help.join(" · ").into();
        field["warn"] = problem.into();
        field
    }
    fn label_of(&self, v: &Value) -> String {
        match &self.kind {
            Kind::Choice(all) => all.iter().find(|c| c.0 == *v).map_or_else(|| text(v), |c| c.1.clone()),
            Kind::Number { unit, .. } => format!("{} {unit}", text(v)).trim().into(),
            _ => text(v),
        }
    }

    /// None: it was left empty, and may be.
    fn check(&self, typed: &Value, now: i64) -> Result<Option<Value>, String> {
        let mut said = text(typed).trim().to_string();
        if matches!(&self.kind, Kind::Choice(all) if said == open(all)) {
            said.clear();
        }
        if self.kind == Kind::Switch {
            return Ok(Some((*typed == true).into()));
        }
        if said.is_empty() {
            return if !self.optional {
                Err("Required".into())
            } else {
                Ok(self.default.clone().map(|d| if d == "today" { clock::iso(now).into() } else { d }))
            };
        }
        let value = match &self.kind {
            Kind::Text { most, not } => {
                if said.chars().count() > *most {
                    return Err(format!("At most {most} characters"));
                }
                if not.contains(&same(&said)) {
                    return Err("Already in the list".into());
                }
                said.into()
            }
            Kind::Number { min, max, decimals, .. } => {
                let written = said.replace(',', ".");
                let plain = written.trim_start_matches(['-', '+']).chars().all(|c| c.is_ascii_digit() || c == '.');
                let n = written.parse::<f64>().ok().filter(|n| plain && n.is_finite()).ok_or("Not a number")?;
                let after = written.split_once('.').map_or(0, |p| p.1.trim_end_matches('0').len());
                if after > *decimals {
                    return Err(match decimals {
                        0 => "Whole numbers only".into(),
                        1 => "At most 1 decimal".into(),
                        d => format!("At most {d} decimals"),
                    });
                }
                if n.abs() > 9e15 {
                    return Err("Too large".into());
                }
                let shown = super::cards::shown;
                if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                    return Err(match (min, max) {
                        (Some(a), Some(b)) => format!("From {} to {}", shown(*a), shown(*b)),
                        (Some(a), None) => format!("At least {}", shown(*a)),
                        (_, b) => format!("At most {}", shown(b.unwrap_or_default())),
                    });
                }
                if n.fract() == 0.0 { (n as i64).into() } else { n.into() }
            }
            Kind::Date { min, max } => {
                let day = clock::parse_day(&said).ok_or("Not a valid date")?;
                let limit = |v: &Value| match v.as_str() {
                    Some("today") => clock::parse_day(&clock::iso(now)).map(|d| (d, "today".to_string())),
                    Some(d) => clock::parse_day(d).map(|at| (at, d.to_string())),
                    None => None,
                };
                if let Some((_, first)) = limit(min).filter(|m| day < m.0) {
                    return Err(format!("Not before {first}"));
                }
                if let Some((_, last)) = limit(max).filter(|m| day > m.0) {
                    return Err(format!("Not after {last}"));
                }
                clock::iso(day).into()
            }
            Kind::Time => {
                let (h, m) = said.split_once(':').ok_or("Not a valid time")?;
                let part = |t: &str, most: u32| t.parse::<u32>().ok().filter(|n| *n <= most && (1..=2).contains(&t.len()));
                let (h, m) = part(h, 23).zip(part(m, 59)).ok_or("Not a valid time")?;
                format!("{h:02}:{m:02}").into()
            }
            Kind::Choice(all) => all.iter().find(|c| c.1 == said).map(|c| c.0.clone()).ok_or("Not one of the choices")?,
            Kind::App | Kind::Switch => said.into(),
        };
        Ok(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::super::cards::What;
    use super::*;

    fn form(fields: Value) -> Form {
        Form::read(&Action {
            what: What::Run("add".into()),
            label: "Add".into(),
            form: Some(json!({ "fields": fields })),
            danger: false,
            above: false,
        })
        .unwrap()
    }
    fn checked(field: Value, typed: Value) -> Value {
        let mut field = field;
        field["name"] = "x".into();
        match form(json!([field])).check(&json!({ "x": typed }), clock::parse_day("2026-12-24").unwrap()) {
            Ok(v) => v["x"].clone(),
            Err(e) => e[0].1.clone().into(),
        }
    }

    #[test]
    fn each_kind_checks_what_was_typed() {
        let number = json!({ "kind": "number", "min": 1, "max": 5, "decimals": 1 });
        let day = json!({ "kind": "date", "min": "2026-12-01", "max": "today" });
        let words = json!({ "kind": "text", "max": 6, "notIn": ["Hair  cut"] });
        let choice = json!({ "kind": "choice", "choices": ["good", { "value": 2, "label": "Two" }] });
        for (field, typed, wanted) in [
            (&number, json!("2,5"), json!(2.5)),
            (&number, json!("3.0"), json!(3)),
            (&number, json!("2.55"), json!("At most 1 decimal")),
            (&number, json!("9"), json!("From 1 to 5")),
            (&number, json!("inf"), json!("Not a number")),
            (&number, json!("1e3"), json!("Not a number")),
            (&number, json!(" "), json!("Required")),
            (&day, json!("2026-12-24"), json!("2026-12-24")),
            (&day, json!("2026-12-25"), json!("Not after today")),
            (&day, json!("2026-11-30"), json!("Not before 2026-12-01")),
            (&day, json!("24.12."), json!("Not a valid date")),
            (&words, json!(" abc "), json!("abc")),
            (&words, json!("hair CUT"), json!("At most 6 characters")),
            (&json!({ "kind": "text", "notIn": ["Hair  cut"] }), json!("hair CUT "), json!("Already in the list")),
            (&choice, json!("Two"), json!(2)),
            (&choice, json!("three"), json!("Not one of the choices")),
            (&json!({ "kind": "time" }), json!("7:05"), json!("07:05")),
            (&json!({ "kind": "time" }), json!("24:00"), json!("Not a valid time")),
            (&json!({ "kind": "switch" }), json!(true), json!(true)),
            (&json!({ "kind": "number", "optional": true, "default": 30 }), json!(""), json!(30)),
            (&json!({ "kind": "date", "optional": true, "default": "today" }), json!(""), json!("2026-12-24")),
            (&json!({ "kind": "text", "optional": true }), json!(""), json!(null)),
        ] {
            assert_eq!(checked(field.clone(), typed.clone()), wanted, "{field} {typed}");
        }
    }

    #[test]
    fn a_form_keeps_what_was_typed() {
        let f = form(
            json!([{ "name": "what", "kind": "text", "label": "What" }, { "name": "n", "kind": "number", "unit": "kg", "optional": true }]),
        );
        let view = f.view(&json!({ "what": "Tea" }), &[("what".into(), "Already in the list".into())]);
        let fields = &view.cards[0]["form"];
        assert_eq!((&fields[0]["text"], &fields[0]["warn"]), (&json!("Tea"), &json!("Already in the list")));
        assert_eq!((&fields[1]["help"], &fields[1]["warn"]), (&json!("kg · Optional"), &json!(null)));
        // One about the whole form comes first.
        assert_eq!(f.view(&json!({}), &[(String::new(), "Too late".into())]).cards[0]["text"], "Too late");
        assert_eq!(view.buttons.len(), 1);
        // Nothing chosen yet has something to look at, and is still nothing.
        let two = |more: Value| {
            let mut f = json!({ "name": "mood", "kind": "choice", "choices": ["good", "bad"] });
            more.as_object().unwrap().iter().for_each(|(k, v)| f[k] = v.clone());
            form(json!([f, { "name": "n", "kind": "number", "optional": true }]))
        };
        let (must, may) = (two(json!({})), two(json!({ "optional": true, "value": "bad" })));
        let first = |f: &Form| f.view(&Value::Null, &[]).cards[0]["form"][0].clone();
        assert_eq!((&first(&must)["choice"], &first(&must)["options"]), (&json!("–"), &json!(["–", "good", "bad"])));
        assert_eq!((&first(&may)["choice"], &first(&may)["options"]), (&json!("bad"), &json!(["–", "good", "bad"])));
        assert_eq!(must.check(&json!({ "mood": "–" }), 0), Err(vec![("mood".into(), "Required".into())]));
        assert!(may.check(&json!({ "mood": "–" }), 0).unwrap()["mood"].is_null());
        // One choice alone is a list, and none at all a question.
        let mood = form(json!([{ "name": "mood", "kind": "choice", "choices": ["good", "bad"] }]));
        assert_eq!(
            (mood.view(&json!({}), &[]).cards[0]["list"][1]["id"].as_str(), mood.chosen(1)),
            (Some("choice1"), Some(json!({ "mood": "bad" })))
        );
        assert!(mood.chosen(2).is_none() && form(json!([])).view(&json!({}), &[]).cards.is_empty());
        let bad = |f: Value| {
            let a = Action {
                what: What::Run("x".into()),
                label: String::new(),
                form: Some(json!({ "fields": [f] })),
                danger: false,
                above: false,
            };
            Form::read(&a).unwrap_err()
        };
        assert!(bad(json!({ "name": "1x", "kind": "text" })).contains("field 1: name"));
        assert!(bad(json!({ "name": "x", "kind": "colour" })).contains("text, number, date"));
        assert!(bad(json!({ "name": "x", "kind": "choice" })).contains("1 to 12"));
    }
}
