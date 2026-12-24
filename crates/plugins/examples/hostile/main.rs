//! The worker with one more function for scripts, `attack(name, argument)`, which runs native code. For the tests only: it imitates a
//! plugin that found a hole in Lua or QuickJS.
mod attacks;

fn main() {
    launcher_plugins::worker::main_with(attacks::run);
}
