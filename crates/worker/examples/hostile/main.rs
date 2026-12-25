//! The worker with one more function for scripts, `attack(name, argument)`, which runs native code. For the tests only: it imitates a
//! plugin that found a hole in Lua or QuickJS.
mod attacks;

/// The rules of New York, written out: 5 hours behind, and 4 from the second Sunday in March to the first one in November.
const ZONE: &str = "EST5EDT,M3.2.0,M11.1.0";

fn main() {
    launcher_worker::main_with(ZONE, attacks::run);
}
