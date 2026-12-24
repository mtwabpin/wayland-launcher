//! Apps: desktop entries, icons, search, and starting programs.
use launcher_core::Provider;

#[derive(Default)]
pub struct Apps;

impl Provider for Apps {
    fn id(&self) -> &str {
        "apps"
    }
}
