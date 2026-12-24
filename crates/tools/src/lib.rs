//! Tools: calculator, units, dates, timers, and shell commands with "$".
use launcher_core::Provider;

#[derive(Default)]
pub struct Tools;

impl Provider for Tools {
    fn id(&self) -> &str {
        "tools"
    }
}
