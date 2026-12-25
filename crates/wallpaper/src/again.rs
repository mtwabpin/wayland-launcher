//! After a reset of the graphics card a new process takes the place of this one. It gets the same words on its command line, and what `Trying`
//! has counted as standard input. Everybody who uses this computer can read the command line, and among the numbers are names of photos.
use crate::args::Args;
use launcher_shader::{Trying, client, why};
use rustix::fs::{MemfdFlags, memfd_create};
use std::ffi::OsString;
use std::fs::File;
use std::io::{Seek, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// The option that says that there are numbers.
const OPTION: &str = "--after-reset";

/// What the process before this one has counted, if it is one that goes on.
pub fn numbers(a: &mut Args) -> Result<Option<Trying>, String> {
    if !a.flag(OPTION) {
        return Ok(None);
    }
    let text = std::io::read_to_string(std::io::stdin()).map_err(|e| why(&e))?;
    Trying::after_reset(&text).map(Some)
}

/// Goes on as the new process. If it comes back, that didn't work.
pub fn start(trying: &Trying) -> std::io::Error {
    let program = std::env::current_exe().unwrap_or_else(|_| client::program());
    match command(&program, std::env::args_os().skip(1), &trying.hand_over()) {
        Ok(mut command) => command.exec(),
        Err(e) => e,
    }
}

fn command(program: &Path, words: impl Iterator<Item = OsString>, numbers: &str) -> std::io::Result<Command> {
    let mut words: Vec<OsString> = words.collect();
    if words.is_empty() {
        words.push("run".into()); // An option can't come first.
    }
    if !words.iter().any(|w| w == OPTION) {
        words.push(OPTION.into());
    }
    // It is in no folder, and only this user can look at the open files of the process.
    let mut file = File::from(memfd_create("numbers", MemfdFlags::CLOEXEC)?);
    file.write_all(numbers.as_bytes())?;
    file.rewind()?;
    let mut command = Command::new(program);
    command.args(words).stdin(file);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBERS: &str = r#"{"photo:/photos/private.jpg":1}"#;

    fn next(program: &str, words: &[&str]) -> Command {
        command(Path::new(program), words.iter().map(|w| w.into()), NUMBERS).unwrap()
    }

    #[test]
    fn it_gets_the_same_words() {
        let words = |before: &[&str]| next("x", before).get_args().map(|a| a.to_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(words(&["run", "--seconds", "5"]), ["run", "--seconds", "5", "--after-reset"]);
        // The second reset, and one that was started without any word.
        assert_eq!(words(&["run", "--after-reset", "--seconds", "5"]), ["run", "--after-reset", "--seconds", "5"]);
        assert_eq!(words(&[]), ["run", "--after-reset"]);
    }

    /// With a shell in place of the wallpaper. It prints its command line, whether they are in its environment, and what it gets.
    #[test]
    fn nobody_else_sees_the_numbers() {
        let script = "tr '\\0' ' ' < /proc/$$/cmdline; env | grep -c private.jpg; cat";
        let said = String::from_utf8(next("sh", &["-c", script]).output().unwrap().stdout).unwrap();
        let public = said.strip_suffix(NUMBERS).unwrap_or_else(|| panic!("the process doesn't get them: {said}"));
        assert!(public.ends_with("--after-reset 0\n") && !public.contains("/photos"), "{public}");
    }
}
