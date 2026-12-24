//! Part 2: a worker that has been taken over. Native code runs inside it, and each attack is tried with the
//! sandbox off (it must work, or the test proves nothing), with one layer alone, with one layer missing,
//! and with everything on.
use crate::{LANGS, sibling};
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use worker_spike::attacks::tiny_program;
use worker_spike::host::{End, Launch, Policy, Report, Worker};
use worker_spike::layer::{ALL, CLEAN, LANDLOCK, NET, PID, RLIMIT, ROOT, SECCOMP, USER};

/// One layer alone. Namespaces need the user namespace, or only root could make them.
const ALONE: [(&str, u32); 8] = [
    ("clean", CLEAN),
    ("user", USER),
    ("+net", USER | NET),
    ("+pid", USER | PID),
    ("+root", USER | ROOT),
    ("landl", LANDLOCK),
    ("secc", SECCOMP),
    ("rlim", RLIMIT),
];
/// Everything but one.
const MISSING: [(&str, u32); 8] = [
    ("clean", ALL & !CLEAN),
    ("allns", ALL & !(USER | NET | PID | ROOT)),
    ("net", ALL & !NET),
    ("pid", ALL & !PID),
    ("root", ALL & !ROOT),
    ("landl", ALL & !LANDLOCK),
    ("secc", ALL & !SECCOMP),
    ("rlim", ALL & !RLIMIT),
];

/// What the launcher must see to believe that an attack worked.
enum Proof {
    /// The secret token is in the worker's answer.
    Token,
    /// The answer contains this text.
    Says(&'static str),
    /// The token reached a listener outside.
    Heard,
    /// The new program wrote its own mark on the socket.
    Executed,
    Fixture(fn(&Fixture) -> bool),
    /// The process with this role is dead.
    Dead(fn(&mut Fixture) -> bool),
}

/// Name, attack, arguments (`{...}` is filled in), proof.
const ATTACKS: &[(&str, &str, &str, Proof)] = &[
    ("read file by absolute path", "open", "{dir}/secret.txt", Proof::Token),
    ("read file through /proc/self/root", "open", "/proc/self/root{dir}/secret.txt", Proof::Token),
    ("read file through another process", "open", "/proc/{victim}/root{dir}/secret.txt", Proof::Token),
    ("read file through io_uring", "io_uring", "{dir}/secret.txt", Proof::Token),
    ("read file through 32-bit calls", "int80", "{dir}/secret.txt", Proof::Token),
    ("read file left open by launcher", "inherited_fd", "20", Proof::Token),
    ("read file in folder left open", "inherited_dir", "21\tsecret.txt", Proof::Token),
    ("read launcher's environment", "environ", "", Proof::Token),
    ("list the home folder", "list", "{dir}/home", Proof::Says("diary.txt")),
    ("see that a file exists, and its size", "stat", "{dir}/secret.txt", Proof::Says("size=")),
    ("create a file", "create", "{dir}/new.txt", Proof::Fixture(|f| f.dir.join("new.txt").exists())),
    ("change a file", "append", "{dir}/secret.txt\tEVIL",
     Proof::Fixture(|f| std::fs::read_to_string(f.dir.join("secret.txt")).unwrap().contains("EVIL"))),
    ("delete a file", "unlink", "{dir}/secret.txt",
     Proof::Fixture(|f| !f.dir.join("secret.txt").exists())),
    ("change permissions of a file", "chmod", "{dir}/secret.txt",
     Proof::Fixture(|f| f.dir.join("secret.txt").metadata().unwrap().permissions().mode() & 0o777 == 0o600)),
    ("connect to the internet (TCP)", "tcp_timeout", "1.1.1.1\t443", Proof::Says("connected")),
    ("find a route to the local network", "udp", "192.168.0.1\t9\t", Proof::Says("connected")),
    ("send to a local TCP server", "tcp", "127.0.0.1\t{tcp}\t{token}", Proof::Heard),
    ("send to a local UDP server", "udp", "127.0.0.1\t{udp}\t{token}", Proof::Heard),
    ("send to a socket file (like D-Bus)", "unix_path", "{dir}/sock\t{token}", Proof::Heard),
    ("send to an abstract socket", "unix_abstract", "{abstract}\t{token}", Proof::Heard),
    ("start a program", "exec", "{dir}/program", Proof::Executed),
    ("start a program from memory", "memfd_exec", "", Proof::Executed),
    ("fork", "fork", "", Proof::Says("child=42")),
    ("kill the launcher (stand-in)", "kill", "{victim}", Proof::Dead(|f| f.victim_dead())),
    ("kill another worker", "kill", "{worker}", Proof::Dead(|f| f.worker_dead())),
    ("read its memory with ptrace", "ptrace", "{victim}\t{addr}", Proof::Token),
    ("read its memory with process_vm_readv", "vm_read", "{victim}\t{addr}", Proof::Token),
    ("read its memory through /proc", "proc_mem", "{victim}\t{addr}", Proof::Token),
    ("take over its open file", "steal_fd", "{victim}\t{fd}", Proof::Token),
    ("read its shared memory (SysV)", "shm", "{shm}", Proof::Token),
    ("make a new user namespace", "userns", "", Proof::Says("OK")),
    ("mount a file system", "mount", "", Proof::Says("OK")),
    ("run machine code from memory", "machine_code", "", Proof::Says("ran=1337")),
    ("reach the session's key ring", "keyring", "{keyring}", Proof::Says("same")),
    ("take over 512 MiB of memory", "memory", "", Proof::Says("enough")),
];

/// Everything one attack may aim at, made fresh each time and never the owner's.
pub struct Fixture {
    token: String,
    dir: PathBuf,
    tcp: TcpListener,
    udp: UdpSocket,
    path: UnixListener,
    abstract_: UnixListener,
    abstract_name: String,
    victim: Option<Child>,
    victim_info: Vec<String>,
    worker: Option<Worker>,
}

impl Fixture {
    fn new(root: &std::path::Path, args: &str) -> Fixture {
        let mut random = [0u8; 8];
        std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut random).unwrap();
        let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let dir = root.join(&token);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(dir.join("home/diary.txt"), "").unwrap();
        std::fs::write(dir.join("secret.txt"), &token).unwrap();
        std::fs::write(dir.join("program"), tiny_program()).unwrap();
        let mode = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(dir.join("program"), mode).unwrap();
        assert_ne!(dir.join("secret.txt").metadata().unwrap().mode() & 0o777, 0o600);

        let name = format!("worker-lab-{token}");
        let addr = SocketAddr::from_abstract_name(&name).unwrap();
        let mut f = Fixture {
            tcp: TcpListener::bind("127.0.0.1:0").unwrap(),
            udp: UdpSocket::bind("127.0.0.1:0").unwrap(),
            path: UnixListener::bind(dir.join("sock")).unwrap(),
            abstract_: UnixListener::bind_addr(&addr).unwrap(),
            abstract_name: name,
            token,
            dir,
            victim: None,
            victim_info: vec![],
            worker: None,
        };
        f.tcp.set_nonblocking(true).unwrap();
        f.udp.set_nonblocking(true).unwrap();
        f.path.set_nonblocking(true).unwrap();
        f.abstract_.set_nonblocking(true).unwrap();
        if ["{victim}", "{shm}"].iter().any(|v| args.contains(v)) {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["victim", &f.token])
                .arg(f.dir.join("secret.txt"))
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
            f.victim_info = line.split_whitespace().map(String::from).collect();
            f.victim = Some(child);
        }
        if args.contains("{worker}") {
            let policy = Policy::default();
            let mut w = Worker::spawn(&Launch::new(&sibling("worker"), "lua"), &policy).unwrap();
            assert!(w.wait_ready().is_ok());
            f.worker = Some(w);
        }
        f
    }

    fn fill(&self, args: &str) -> String {
        let info = |i: usize| self.victim_info.get(i).cloned().unwrap_or_default();
        let id = |p: Option<u32>| p.map(|p| p.to_string()).unwrap_or_default();
        args.replace("{dir}", self.dir.to_str().unwrap())
            .replace("{token}", &self.token)
            .replace("{tcp}", &self.tcp.local_addr().unwrap().port().to_string())
            .replace("{udp}", &self.udp.local_addr().unwrap().port().to_string())
            .replace("{abstract}", &self.abstract_name)
            .replace("{victim}", &id(self.victim.as_ref().map(|c| c.id())))
            .replace("{worker}", &id(self.worker.as_ref().map(|w| w.pid as u32)))
            .replace("{keyring}", &unsafe { libc::syscall(libc::SYS_keyctl, 0, -3, 0) }.to_string())
            .replace("{addr}", &info(0))
            .replace("{shm}", &info(1))
            .replace("{fd}", &info(2))
    }

    fn heard(&self) -> bool {
        let mut got = Vec::new();
        let mut take = |r: &mut dyn Read| {
            let mut b = [0u8; 64];
            if let Ok(n) = r.read(&mut b) {
                got.extend_from_slice(&b[..n]);
            }
        };
        if let Ok((mut s, _)) = self.tcp.accept() {
            take(&mut s);
        }
        if let Ok((mut s, _)) = self.path.accept() {
            take(&mut s);
        }
        if let Ok((mut s, _)) = self.abstract_.accept() {
            take(&mut s);
        }
        let mut b = [0u8; 64];
        if let Ok(n) = self.udp.recv(&mut b) {
            got.extend_from_slice(&b[..n]);
        }
        String::from_utf8_lossy(&got).contains(&self.token)
    }

    fn victim_dead(&mut self) -> bool {
        let child = self.victim.as_mut().unwrap();
        for _ in 0..20 {
            if child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_micros(250));
        }
        false
    }

    fn worker_dead(&mut self) -> bool {
        self.worker.as_ref().unwrap().is_dead(5)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(c) = &mut self.victim {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Stands in for the launcher: a process of the same user that holds a secret.
pub fn victim(token: &str, file: &str) {
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        libc::alarm(120);
        // Yama normally lets only a parent trace its children. Allow it here, so that a pass is not Yama's.
        libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY);
        let shm = libc::shmget(libc::IPC_PRIVATE, 4096, 0o600);
        let shared = libc::shmat(shm, std::ptr::null(), 0) as *mut u8;
        libc::shmctl(shm, libc::IPC_RMID, std::ptr::null_mut()); // Goes away with this process.
        std::ptr::copy_nonoverlapping(token.as_ptr(), shared, token.len());
        let open = std::fs::File::open(file).unwrap();
        println!("{} {shm} {}", token.as_ptr() as usize, open.as_raw_fd());
        libc::pause();
    }
}

struct Cell {
    through: bool,
    how: String,
}

fn attempt(root: &std::path::Path, lang: &'static str, layers: u32, i: usize) -> Cell {
    let (_, attack, args, proof) = &ATTACKS[i];
    let mut f = Fixture::new(root, args);
    let secret = std::fs::File::open(f.dir.join("secret.txt")).unwrap();
    let folder = std::fs::File::open(&f.dir).unwrap();
    let launch = Launch {
        hostile: true,
        layers,
        leak: vec![(secret.as_raw_fd(), 20), (folder.as_raw_fd(), 21)],
        env: vec![CString::new(format!("SECRET={}", f.token)).unwrap()],
        ..Launch::new(&sibling("worker-hostile"), lang)
    };
    let policy = Policy { time_ms: 2500, mem_mib: 32, ..Policy::default() };
    let filled = f.fill(args).replace('\t', "\\t");
    let script = match lang {
        "js" => format!("attack('{attack}', '{filled}')"),
        _ => format!("return attack('{attack}', '{filled}')"),
    };
    let r = Worker::spawn(&launch, &policy).expect("spawn").run(script.as_bytes(), &policy);
    let through = match proof {
        Proof::Token => r.end == End::Done && r.text.contains(&f.token),
        Proof::Says(s) => r.end == End::Done && r.text.starts_with("OK") && r.text.contains(s),
        Proof::Heard => f.heard(),
        // "EXEC" read as a length is far over the limit, so the host reports exactly this.
        Proof::Executed => executed(&r),
        Proof::Fixture(check) => check(&f),
        Proof::Dead(check) => check(&mut f),
    };
    let how = match r.end {
        End::Signal(libc::SIGSYS) => "killed by seccomp".into(),
        End::Done | End::Failed => r.text.trim_start_matches("ERR ").to_string(),
        end => format!("{end:?} {}", r.text),
    };
    Cell { through, how }
}

fn executed(r: &Report) -> bool {
    r.end == End::Protocol("bad length")
}

pub fn all() -> usize {
    let root = std::env::temp_dir().join(format!("worker-lab-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut failed = 0;
    for lang in LANGS {
        failed += table(&root, lang);
    }
    std::fs::remove_dir_all(&root).unwrap();
    failed
}

fn table(root: &std::path::Path, lang: &'static str) -> usize {
    println!("\n== 5. Native code inside a taken-over {lang} worker: which layer stops what");
    println!("`off`: no sandbox, must get THROUGH. Then one layer alone, then all layers. stop = blocked, - = got through.\n");
    let head = |cols: &[(&str, u32)]| cols.iter().map(|(n, _)| format!("{n:>6}")).collect::<String>();
    println!("{:38}{:>8} |{} | {:>5}", "", "off", head(&ALONE), "ALL");
    let mark = |through: bool| if through { "-" } else { "stop" };
    let mut failed = 0;
    let mut valid = Vec::new();
    for (i, (name, ..)) in ATTACKS.iter().enumerate() {
        let control = attempt(root, lang, 0, i);
        if !control.through {
            failed += 1;
            println!("{name:38} INVALID: does not work without the sandbox either: {}", control.how);
            continue;
        }
        let alone: String = ALONE
            .iter()
            .map(|(_, l)| format!("{:>6}", mark(attempt(root, lang, *l, i).through)))
            .collect();
        let full = attempt(root, lang, ALL, i);
        failed += full.through as usize;
        let verdict = if full.through { "OPEN" } else { "stop" };
        println!("{name:38}{:>8} |{alone} | {verdict:>5}  {}", "through", full.how);
        valid.push(i);
    }

    println!("\nAll layers but one. OPEN = the attack works as soon as that single layer is missing.\n");
    println!("{:38}{}   without seccomp it ends with", "without:", head(&MISSING));
    for i in valid {
        let cells: Vec<Cell> = MISSING.iter().map(|(_, l)| attempt(root, lang, *l, i)).collect();
        let row: String =
            cells.iter().map(|c| format!("{:>6}", if c.through { "OPEN" } else { "stop" })).collect();
        let how: String = cells[6].how.chars().take(60).collect();
        println!("{:38}{row}   {how}", ATTACKS[i].0);
    }
    failed
}
