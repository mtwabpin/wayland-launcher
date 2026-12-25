//! Finds names in the index, with the same rules as for apps and windows.
use crate::index::{Entry, Index, folded, root_name, title};
use launcher_core::matching::{Search, Texts};
use memchr::memchr;
use memchr::memmem::Finder;

pub struct Found {
    pub entry: usize,
    pub title: String,
    /// The letters of the title that matched.
    pub matched: Vec<u32>,
}

/// So many words fit into one number.
const WORDS: usize = 32;

impl Index {
    /// The best ones first, at most `most`. Every word has to fit: into the name, or into the name of a folder above, but one at least into the name.
    pub fn find(&self, text: &str, most: usize, cancelled: impl Fn() -> bool) -> Vec<Found> {
        let words: Vec<String> = text.split_whitespace().map(folded).collect();
        if words.is_empty() || words.len() > WORDS {
            return vec![];
        }
        let finders: Vec<Finder> = words.iter().map(Finder::new).collect();
        // One bit for each word.
        let within =
            |name: &[u8]| finders.iter().enumerate().filter(|(_, f)| f.find(name).is_some()).fold(0u32, |all, (i, _)| all | 1 << i);
        let every = u32::MAX >> (WORDS - words.len());
        let mut search = Search::new(text);
        // Better names have the higher score. Of equal ones the shorter comes first, and then the one nearer to the top.
        let mut hits: Vec<(i32, usize, u32)> = vec![];
        let mut rank = |i: usize, entry: &Entry, name: bool| {
            search.hit(&self.texts(entry, name).1).map(|hit| (-hit.score, self.name(entry).len(), i as u32))
        };
        // What is in the names of a folder and of those above it.
        let mut above: Vec<u32> = self.roots.iter().map(|r| within(folded(&root_name(r)).as_bytes())).collect();
        for (i, entry) in self.entries.iter().enumerate() {
            if i % 1024 == 0 && cancelled() {
                return vec![];
            }
            let (own, outer) = (within(self.seen(entry)), above[entry.folder as usize]);
            if entry.is_folder {
                above.push(own | outer);
            }
            if own != 0 && own | outer == every {
                hits.extend(rank(i, entry, own == every));
            }
        }
        // Only a few names have the words in them. Perhaps the letters are first letters, or some are missing: "vsc", "invce".
        if hits.len() < most && words.iter().all(|w| w.chars().count() > 2) {
            let sure: Vec<u32> = hits.iter().map(|h| h.2).collect(); // In order.
            for (i, entry) in self.entries.iter().enumerate() {
                if i % 1024 == 0 && cancelled() {
                    return vec![];
                }
                if words.iter().all(|w| scattered(w, self.seen(entry))) && sure.binary_search(&(i as u32)).is_err() {
                    hits.extend(rank(i, entry, true));
                }
            }
        }
        if hits.len() > most {
            hits.select_nth_unstable(most);
            hits.truncate(most);
        }
        hits.sort_unstable();
        let found = hits.into_iter().map(|(_, _, i)| {
            let entry = &self.entries[i as usize];
            let own = within(self.seen(entry)) == every;
            let (title, texts) = self.texts(entry, own);
            let hit = search.hit(&texts);
            Found { entry: i as usize, title, matched: hit.map(|h| h.matched).unwrap_or_default() }
        });
        found.collect()
    }

    /// The title, and what a search compares: the name, and the folders when the name alone isn't enough.
    fn texts(&self, entry: &Entry, name: bool) -> (String, Texts) {
        let title = title(self.name(entry));
        let above = if name { vec![] } else { self.above(entry) };
        let texts = Texts::new(&title, above.iter().map(String::as_str));
        (title, texts)
    }
}

/// Whether the letters of the word come one after the other in the name, with anything between them.
fn scattered(word: &str, mut name: &[u8]) -> bool {
    word.bytes().all(|b| match memchr(b, name) {
        Some(at) => {
            name = &name[at + 1..];
            true
        }
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::LIMITS;

    /// "docs/" is a folder.
    fn index(names: &[&str]) -> Index {
        let mut index = Index::of(vec!["/r/Papers".into()]);
        let mut folders = vec![("", 0)];
        for name in names {
            let (path, is_folder) = (name.trim_end_matches('/'), name.ends_with('/'));
            let (folder, own) = path.rsplit_once('/').unwrap_or(("", path));
            let number = folders.iter().find(|f| f.0 == folder).unwrap().1;
            assert!(index.add(number, own.as_bytes(), is_folder, &LIMITS));
            if is_folder {
                folders.push((path, folders.len() as u32));
            }
        }
        index
    }

    #[test]
    fn best_first() {
        let index = index(&[
            "tax.pdf", "tax/", "old/", "2025/", "VisualStudioCode.txt", "Größe.md", "tax/notes.txt", "old/tax", "2025/tax.pdf",
            "2025/syntax.txt", "2025/Tax Letter.odt", "2025/holiday.jpg",
        ]);
        let find = |text: &str| -> Vec<String> {
            index
                .find(text, 50, || false)
                .iter()
                .map(|f| {
                    let entry = &index.entries[f.entry];
                    let marked =
                        f.title.chars().enumerate().map(|(i, c)| if f.matched.contains(&(i as u32)) { c } else { '.' }).collect::<String>();
                    format!("{}/{} {marked}", index.folder(entry).strip_prefix("/r/Papers").unwrap().display(), f.title)
                })
                .collect()
        };
        assert_eq!(
            find("tax"),
            [
                "/tax tax", "old/tax tax", "/tax.pdf tax....", "2025/tax.pdf tax....", "2025/Tax Letter.odt Tax...........",
                "2025/syntax.txt ...tax...."
            ]
        );
        // A word may be the name of a folder, but not all of them.
        assert_eq!(find("2025 tax"), ["2025/tax.pdf tax....", "2025/Tax Letter.odt Tax...........", "2025/syntax.txt ...tax...."]);
        assert_eq!(find("papers holi"), ["2025/holiday.jpg holi......."]);
        assert_eq!(find("2025"), ["/2025 2025"]);
        assert_eq!(find("vsc"), ["/VisualStudioCode.txt V.....S.....C......."]);
        assert_eq!((find("GRÖß")[0].as_str(), find("größe")[0].as_str()), ("/Größe.md Größ....", "/Größe.md Größe..."));
        for nothing in ["", "  ", "zzz", "tax zzz", "2025 zzz", "f"] {
            assert!(find(nothing).is_empty(), "{nothing:?} {:?}", find(nothing));
        }
        assert!(find(&"tax ".repeat(33)).is_empty() && find(&"tax ".repeat(32)).len() == 6);
        assert!(index.find("tax", 50, || true).is_empty());
        assert_eq!(index.find("tax", 2, || false).iter().map(|f| f.entry).collect::<Vec<_>>(), [1, 7]);
    }

    /// The quick way must find what the slow one does: ask `matching` about every name.
    #[test]
    fn leaves_nothing_out() {
        let pieces = [
            "a", "tax", "Tax", " ", "-", ".", "ß", "İ", "é", "e\u{301}", "\u{1f600}", "漢字", "\n", "\u{200d}", "20", "25", "OFF",
            "report", "\u{202e}",
        ];
        let mut seed = 7_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize
        };
        let mut make = |most: usize| (0..1 + next() % most).map(|_| pieces[next() % pieces.len()]).collect::<String>();
        let names: Vec<String> = (0..2000).map(|_| make(6)).collect();
        let index = index(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let texts: Vec<Texts> = names.iter().map(|n| Texts::new(&title(n.as_bytes()), [])).collect();
        let mut seen = 0;
        for _ in 0..300 {
            let text = make(3);
            let mut found: Vec<usize> = index.find(&text, usize::MAX, || false).iter().map(|f| f.entry).collect();
            found.sort();
            let mut search = Search::new(&text);
            let short = text.split_whitespace().any(|w| folded(w).chars().count() < 3);
            let wanted: Vec<usize> = (0..names.len()).filter(|i| !text.trim().is_empty() && search.hit(&texts[*i]).is_some()).collect();
            match short {
                false => assert_eq!(found, wanted, "{text:?}"),
                // Two letters are only looked for side by side.
                true => assert!(found.iter().all(|f| wanted.contains(f)), "{text:?}"),
            }
            seen += found.len();
        }
        assert!(seen > 1000, "{seen}");
    }
}
