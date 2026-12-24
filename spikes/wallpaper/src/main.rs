mod args;
mod bench;
mod export;
mod shader;
mod stats;

const HELP: &str = "shader-wallpaper: milestone 0 prototype

  export SHADER -o FILE.png [--size 3840x2160] [--at 12] [--hour 9] [--theme gruvbox] [--param name=value]
                [--transparent] [--small] [--no-strips] [--job-ms 8]
  bench  [--size 1920x1080] [--frames 120] [--hour 12] [--each] [SHADER...]
  probe  SECONDS PID...      what processes cost, from /proc
  list                       the shaders that come with it

SHADER is a name from `list`, a path to a file, or color:#rrggbb.";

fn main() {
    let mut words = std::env::args().skip(1);
    let command = words.next().unwrap_or_default();
    let a = args::Args::new(words);
    let result = match command.as_str() {
        "export" => export::run(a),
        "bench" => bench::run(a),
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
