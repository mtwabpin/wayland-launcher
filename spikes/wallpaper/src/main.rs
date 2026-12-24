mod args;
mod bench;
mod compiler;
mod control;
mod export;
mod pace;
mod shader;
mod stats;
mod testwin;
mod wallpaper;

const HELP: &str = "shader-wallpaper: milestone 0 prototype

  run    [--shader koi] [--output NAME=SHADER]... [--max-fps 60] [--render-scale 1.0] [--theme gruvbox] [--param name=value]
         [--idle SECONDS] [--pause-behind fullscreen|maximized] [--seconds N] [--socket FILE] [--start-time 14]
         [--job-ms 1] [--fps N, ignores the shader's own rate] [--normal-priority] [--quiet]
  ctl    pause | resume | status | shader SHADER [OUTPUT] | max-fps N | reset | quit      [--socket FILE]
  export SHADER -o FILE.png [--size 3840x2160] [--at 12] [--hour 9] [--theme gruvbox] [--param name=value]
                [--transparent] [--small] [--no-strips] [--job-ms 8]
  bench  [--size 1920x1080] [--frames 120] [--hour 12] [--each] [SHADER...]
  latency SECONDS            how long a small GPU job of another program takes meanwhile
  probe  SECONDS PID...      what processes cost, from /proc
  testwin [--state fullscreen|maximized|window] [--pixels opaque|promised|full|glass] [--blur] [--seconds 5]
  list                       the shaders that come with it

SHADER is a name from `list`, a path to a file, or color:#rrggbb.";

fn main() {
    let mut words = std::env::args().skip(1);
    let command = words.next().unwrap_or_default();
    let a = args::Args::new(words);
    let result = match command.as_str() {
        "run" => wallpaper::run(a),
        "ctl" => control::ask(a),
        "export" => export::run(a),
        "bench" => bench::run(a),
        "testwin" => testwin::run(a),
        "latency" => bench::latency(a),
        "probe" => stats::probe(a),
        "list" => {
            for (name, src) in shader::GALLERY {
                let h = shader::Header::parse(src);
                println!("{name:<12} {:>3} fps  {}  {}", h.fps.map_or("-".into(), |f| f.to_string()), if h.animated { "moves" } else { "still" }, h.name.unwrap_or_default());
            }
            Ok(())
        }
        _ => {
            println!("{HELP}");
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("shader-wallpaper: {e}");
        std::process::exit(1);
    }
}
