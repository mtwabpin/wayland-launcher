//! The command. It runs on every press of the launcher key, so it does as little as possible: one message over the socket.
use launcher_core::ipc::{Connection, Failure, Request, Response};
use launcher_core::{NAME, paths};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const ANSWER: Duration = Duration::from_secs(5);
/// How long the window program may take until it listens.
const START: Duration = Duration::from_secs(10);

const HELP: &str = "\
Usage: {} <command>

  toggle              Show or hide the window. Starts the launcher when it isn't running
  show [text]         Show the window, with this text in the prompt
  hide                Hide the window
  run <line>          Run a line as if it had been typed
      --show          and show the window. Its page gets the keyboard if the window was hidden.
                      Starts the launcher when it isn't running
      --wait          and print its result
  status              Say whether it is running
  reload              Read the settings again
  quit                End the launcher
  start               Run the launcher in the foreground, for a service
  help, version

Exit code: 0 it worked, 1 it failed, 2 the command was wrong.
";

enum End {
    /// Say this and end with 1.
    Failed(String),
    /// Say this and end with 2.
    Usage(String),
}
use End::*;

fn main() -> ExitCode {
    let (code, text) = match run() {
        Ok(()) => return ExitCode::SUCCESS,
        Err(Failed(e)) => (1, e),
        Err(Usage(e)) => (2, format!("{e}. See “{NAME} help”")),
    };
    let _ = writeln!(std::io::stderr(), "{NAME}: {text}");
    ExitCode::from(code)
}

fn run() -> Result<(), End> {
    let mut args = vec![];
    for a in std::env::args_os().skip(1) {
        args.push(a.into_string().map_err(|a| Usage(format!("{a:?} isn't valid text")))?);
    }
    let mut args = args.iter().map(String::as_str);
    let command = args.next().unwrap_or("help");
    let mut rest: Vec<&str> = args.collect();
    let none = |rest: &[&str]| match rest.first() {
        Some(a) => Err(Usage(format!("“{command}” doesn't take “{a}”"))),
        None => Ok(()),
    };
    match command {
        "toggle" => {
            none(&rest)?;
            open(Request::Toggle { token: token() }, None)
        }
        "show" => {
            let text = (!rest.is_empty()).then(|| rest.join(" "));
            open(Request::Show { token: token(), text: text.clone() }, text)
        }
        "hide" => {
            none(&rest)?;
            unless_gone(ask(&Request::Hide, ANSWER)).map(drop)
        }
        "quit" => {
            none(&rest)?;
            quit()
        }
        "run" => {
            let (mut show, mut wait) = (false, false);
            while let Some(flag @ ("--show" | "--wait")) = rest.first().copied() {
                *(if flag == "--show" { &mut show } else { &mut wait }) = true;
                rest.remove(0);
            }
            if rest.first() == Some(&"--") {
                rest.remove(0);
            }
            if rest.is_empty() {
                return Err(Usage("“run” needs a line to run".into()));
            }
            let (line, token) = (rest.join(" "), token());
            let request = if show { Request::RunAndShow { line, wait, token } } else { Request::Run { line, wait, token } };
            let mut launcher = match Connection::open("") {
                Err(Failure::NotRunning) if show => {
                    // Hidden, so that this line opens the window and its page gets the keyboard.
                    start(false)?;
                    connect()?
                }
                there => there.map_err(failed)?,
            };
            let answer = launcher.ask(&request, (!wait).then_some(ANSWER)).map_err(failed).and_then(check)?;
            print(&answer.text)
        }
        "status" => {
            none(&rest)?;
            let answer = ask(&Request::Status, ANSWER)?;
            print(if answer.visible { "running, the window is shown" } else { "running, the window is hidden" })
        }
        "reload" => {
            none(&rest)?;
            ask(&Request::Reload, ANSWER).and_then(|a| print(&a.text))
        }
        "start" => {
            none(&rest)?;
            let program = window_program();
            Err(Failed(format!("can't start {}: {}", program.display(), Command::new(&program).exec())))
        }
        "help" | "--help" | "-h" => print(HELP.replace("{}", NAME).trim_end()),
        "version" | "--version" | "-V" => print(&format!("{NAME} {}", env!("CARGO_PKG_VERSION"))),
        other => Err(Usage(format!("there is no command “{other}”"))),
    }
}

/// `println` panics when the reader has gone, as in `launcher run --wait ... | head -1`.
fn print(text: &str) -> Result<(), End> {
    if !text.is_empty() {
        let _ = writeln!(std::io::stdout(), "{text}");
    }
    Ok(())
}

fn token() -> Option<String> {
    std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty())
}

const NOT_RUNNING: &str = "it isn't running";

fn failed(f: Failure) -> End {
    Failed(match f {
        Failure::NotRunning => format!("{NOT_RUNNING}. “{NAME} toggle” starts it"),
        Failure::Other(e) => e,
    })
}

fn check(answer: Response) -> Result<Response, End> {
    if answer.ok { Ok(answer) } else { Err(Failed(answer.text)) }
}

fn connect() -> Result<Connection, End> {
    Connection::open("").map_err(failed)
}

fn ask(request: &Request, limit: Duration) -> Result<Response, End> {
    connect()?.ask(request, Some(limit)).map_err(failed).and_then(check)
}

/// Nothing to hide or to end when it isn't running, so that isn't a failure.
fn unless_gone<T>(result: Result<T, End>) -> Result<Option<T>, End> {
    match result {
        Ok(t) => Ok(Some(t)),
        Err(Failed(e)) if e.starts_with(NOT_RUNNING) => Ok(None),
        Err(e) => Err(e),
    }
}

fn quit() -> Result<(), End> {
    let Some(mut c) = unless_gone(connect())? else { return Ok(()) };
    c.ask(&Request::Quit, Some(ANSWER)).map_err(failed).and_then(check)?;
    // The connection closes when the process ends. Shorter than the 5 seconds after which the launcher closes a silent one itself.
    if c.closed(Duration::from_secs(4)) { Ok(()) } else { Err(Failed("it got the message, but is still running".into())) }
}

/// Send the request, or start the launcher when nobody is there.
fn open(request: Request, text: Option<String>) -> Result<(), End> {
    match Connection::open("") {
        Ok(mut c) => return c.ask(&request, Some(ANSWER)).map_err(failed).and_then(check).map(drop),
        Err(Failure::NotRunning) => {}
        Err(e) => return Err(failed(e)),
    }
    start(true)?;
    match text {
        Some(_) => ask(&Request::Show { token: None, text }, ANSWER).map(drop),
        None => Ok(()),
    }
}

/// Beside this program first, so that an installed launcher and one under development don't mix.
fn window_program() -> PathBuf {
    let name = format!("{NAME}-ui");
    let beside = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).map(|p| p.with_file_name(&name));
    beside.filter(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// Start the window program on its own, and wait until it listens or fails. If it shows itself, it gets the activation token through the
/// environment.
fn start(show: bool) -> Result<(), End> {
    let program = window_program();
    let log = paths::state().join("output.log");
    let _ = paths::private(&paths::state());
    let output = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&log);
    let (out, err) = match output.and_then(|f| Ok((f.try_clone()?, f))) {
        Ok((a, b)) => (a.into(), b.into()),
        Err(_) => (Stdio::null(), Stdio::null()),
    };
    let home = std::env::home_dir().filter(|h| h.is_dir()).unwrap_or_else(|| "/".into());
    let mut command = Command::new(&program);
    command.stdin(Stdio::null()).stdout(out).stderr(err).current_dir(home);
    if show {
        command.arg("--show");
    } else {
        command.env_remove("XDG_ACTIVATION_TOKEN"); // The line has it, and it is good for one time only.
    }
    // A session of its own: closing the terminal this came from doesn't end it. And no files that whoever called us had open, since they
    // could hold a lock for as long as the launcher runs. An old kernel can't do that, which is no reason not to start.
    // SAFETY: only calls that are allowed between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::close_range(3, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC as libc::c_int);
            rustix::process::setsid().map(drop).map_err(Into::into)
        });
    }
    let mut child = command.spawn().map_err(|e| Failed(format!("can't start {}: {e}", program.display())))?;

    let mut until = Instant::now() + START;
    let mut ended = None;
    while Instant::now() < until {
        if Connection::open("").is_ok() {
            return Ok(());
        }
        if ended.is_none()
            && let Ok(Some(status)) = child.try_wait()
        {
            // Perhaps another one started at the same moment and is just about to listen.
            ended = Some(status);
            until = Instant::now() + Duration::from_secs(1);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = fs::read_to_string(&log).unwrap_or_default();
    let said = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it said nothing");
    Err(Failed(match ended {
        Some(status) => format!("{} ended at once ({status}): {said}. All it said is in {}", program.display(), log.display()),
        None => format!("{} started, but doesn't answer after {} seconds. See {}", program.display(), START.as_secs(), log.display()),
    }))
}
