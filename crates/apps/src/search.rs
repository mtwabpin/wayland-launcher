//! What an app is found by. How it is ranked is in `launcher_core::matching`.
use crate::desktop::App;
use launcher_core::matching::Texts;

/// `name` is what the user sees. The app's own name still counts when they gave it another one.
pub fn texts(app: &App, name: &str) -> Texts {
    let program = crate::exec::program_name(&app.exec);
    let own = if name == app.name { "" } else { &app.name };
    Texts::new(name, [own, &app.generic, &program].into_iter().chain(app.keywords.iter().map(String::as_str)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::matching::Search;

    fn app(name: &str, generic: &str, keywords: &[&str], exec: &str) -> App {
        let keywords = keywords.iter().map(|k| k.to_string()).collect();
        App { name: name.into(), generic: generic.into(), keywords, exec: exec.into(), ..App::default() }
    }

    fn sample() -> Vec<App> {
        vec![
            app("LibreOffice", "Office", &[], "libreoffice %U"),
            app("LibreOffice Writer", "Word Processor", &["Text", "Letter", "Fax"], "libreoffice --writer %U"),
            app("Firewall Configuration", "", &["firewall", "network"], "firewall-config"),
            app("Firefox Developer Edition", "Web Browser", &["Internet", "WWW"], "firefox-devedition"),
            app("Firefox", "Web Browser", &["Internet", "WWW"], "/opt/firefox/firefox %u"),
            app("Visual Studio Code", "Text Editor", &["vscode"], "code %F"),
            app("Vim", "Text Editor", &[], "vim %F"),
            app("kitty", "Terminal emulator", &["shell", "prompt"], "kitty"),
            app("Text Marker", "", &[], "marker"),
            app("Thunderbird", "Mail Client", &["Email"], "env X=1 thunderbird"),
            app("Größenrechner", "", &[], "groessen"),
            app("Éditeur", "", &[], "ed"),
        ]
    }

    fn found(text: &str) -> Vec<String> {
        let mut search = Search::new(text);
        let mut all: Vec<_> = sample().iter().filter_map(|a| Some((-search.hit(&texts(a, &a.name))?.score, a.name.clone()))).collect();
        all.sort_by_key(|a| a.0);
        all.into_iter().map(|a| a.1).collect()
    }

    #[test]
    #[rustfmt::skip]
    fn puts_the_expected_app_first() {
        for (text, first) in [
            ("fire", "Firefox"), ("FIRE", "Firefox"), ("firefox", "Firefox"), ("ff", "Firefox"), ("fox", "Firefox"), ("frefox", "Firefox"),
            ("dev", "Firefox Developer Edition"), ("fire dev", "Firefox Developer Edition"), ("dev fire", "Firefox Developer Edition"),
            ("vsc", "Visual Studio Code"), ("vscode", "Visual Studio Code"), ("code", "Visual Studio Code"), ("vs", "Visual Studio Code"),
            ("term", "kitty"), ("office", "LibreOffice"), ("writer", "LibreOffice Writer"), ("lo", "LibreOffice"), ("low", "LibreOffice Writer"),
            ("mail", "Thunderbird"), ("thunderbird", "Thunderbird"), ("gro", "Größenrechner"), ("grö", "Größenrechner"), ("edit", "Éditeur"),
            ("browser fire", "Firefox"), ("v", "Vim"),
        ] {
            let all = found(text);
            assert_eq!(all.first().map(String::as_str), Some(first), "{text}: {all:?}");
        }
    }

    #[test]
    fn a_new_name_does_not_lose_the_old_one() {
        let texts = texts(&app("Firefox", "", &[], "x"), "Web");
        let score = |text: &str| Search::new(text).hit(&texts).map_or(0, |h| h.score);
        assert!(score("web") > score("fire") && score("fire") >= 600);
    }

    #[test]
    fn leaves_out_what_does_not_fit() {
        assert_eq!(found("fire"), ["Firefox", "Firewall Configuration", "Firefox Developer Edition"]);
        for text in ["env", "zzz", "fire zzz", "opt", "\u{0}", "%"] {
            assert_eq!(found(text), Vec::<String>::new(), "{text:?}");
        }
    }
}
