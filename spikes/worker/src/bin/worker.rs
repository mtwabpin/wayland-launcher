//! worker <lua|js> <memory MiB> <time ms> <host namespace ids>   (started by the host, not by hand)
use worker_spike::{MIB, engine, layer, now_ns, proto, sandbox};

fn main() {
    let t_main = now_ns();
    if let Err(e) = run(t_main) {
        let _ = proto::send(proto::REFUSED, &[e.as_bytes()]);
        proto::exit(70);
    }
}

fn run(t_main: u64) -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok()).ok_or("bad arguments");
    let (mem, time_ms) = (num(2)?, num(3)?);
    let host_ns: Vec<u64> =
        args.get(4).ok_or("bad arguments")?.split(',').filter_map(|n| n.parse().ok()).collect();

    #[cfg(not(feature = "hostile"))]
    let layers = layer::ALL;
    #[cfg(feature = "hostile")]
    let layers = num(5)? as u32 & layer::ALL;

    #[cfg(feature = "hostile")]
    if args.get(6).is_some_and(|a| a == "thread") {
        std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_secs(5)));
    }

    let limits = sandbox::Limits {
        // The engine stops at `mem`. The system limit is the backstop: a growing string needs its old and
        // new copy at once, and the program itself needs some room.
        mem_bytes: (2 * mem + 64) * MIB,
        cpu_seconds: time_ms.div_ceil(1000) + 1,
    };
    let steps = sandbox::enter(layers, &host_ns, &limits)?;

    let engine = engine::Engine::new(&args[1], (mem * MIB) as usize)?;
    let mut marks = t_main.to_le_bytes().to_vec();
    steps.iter().chain(&[now_ns()]).for_each(|t| marks.extend_from_slice(&t.to_le_bytes()));
    proto::send(proto::READY, &[&marks])?;

    let (proto::START, script) = proto::recv() else { proto::exit(71) };
    engine::start_clock(time_ms);
    match engine.run(&script) {
        Ok(text) => proto::finish(proto::DONE_OK, &text),
        Err(text) => proto::finish(proto::DONE_ERROR, text.as_bytes()),
    }
}
