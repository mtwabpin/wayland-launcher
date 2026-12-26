//! GPUI asks its platform for the text system, once. There is no other way to put one of ours in, so this is the whole platform again, and
//! everything but that goes straight on.
use super::Letters;
use futures_channel::oneshot;
use gpui_kit::*;
use smallvec::SmallVec;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

pub struct Ours {
    pub inner: Rc<dyn Platform>,
    pub letters: Arc<Letters>,
}

macro_rules! go_on {
    ($(fn $name:ident($($arg:ident: $kind:ty),*) $(-> $out:ty)?;)*) => {
        $(fn $name(&self, $($arg: $kind),*) $(-> $out)? { self.inner.$name($($arg),*) })*
    };
}

// Methods that the trait could do without are the danger here: one that is missing would quietly do nothing. Clippy names it.
#[deny(clippy::missing_trait_methods)]
#[allow(deprecated)]
impl Platform for Ours {
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.letters.clone()
    }
    go_on! {
        fn platform_info() -> PlatformInfo;
        fn background_executor() -> BackgroundExecutor;
        fn foreground_executor() -> ForegroundExecutor;
        fn run(on_finish_launching: Box<dyn 'static + FnOnce()>);
        fn quit();
        fn set_initial_windowing(request: WindowingRequest);
        fn request_windowing(request: WindowingRequest) -> Task<Result<()>>;
        fn restart(binary_path: Option<PathBuf>, arguments: Vec<OsString>);
        fn activate(ignoring_other_apps: bool);
        fn set_activation_policy(policy: ActivationPolicy);
        fn hide();
        fn hide_other_apps();
        fn unhide_other_apps();
        fn displays() -> Vec<Rc<dyn PlatformDisplay>>;
        fn primary_display() -> Option<Rc<dyn PlatformDisplay>>;
        fn on_displays_changed(callback: Box<dyn FnMut()>);
        fn active_window() -> Option<AnyWindowHandle>;
        fn window_stack() -> Option<Vec<AnyWindowHandle>>;
        fn open_window(handle: AnyWindowHandle, options: WindowParams) -> Result<Box<dyn PlatformWindow>>;
        fn window_appearance() -> WindowAppearance;
        fn set_window_appearance(appearance: Option<WindowAppearance>);
        fn button_layout() -> Option<WindowButtonLayout>;
        fn text_scale_factor() -> f32;
        fn on_text_scale_factor_change(callback: Box<dyn FnMut()>);
        fn open_url(url: &str);
        fn on_open_urls(callback: Box<dyn FnMut(Vec<String>)>);
        fn register_url_scheme(url: &str) -> Task<Result<()>>;
        fn prompt_for_paths(options: PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>>;
        fn prompt_for_new_path(directory: &Path, suggested_name: Option<&str>) -> oneshot::Receiver<Result<Option<PathBuf>>>;
        fn can_select_mixed_files_and_dirs() -> bool;
        fn reveal_path(path: &Path);
        fn open_with_system(path: &Path);
        fn on_quit(callback: Box<dyn FnMut() -> bool>);
        fn on_reopen(callback: Box<dyn FnMut()>);
        fn on_system_sleep(callback: Box<dyn FnMut()>);
        fn on_system_wake(callback: Box<dyn FnMut()>);
        fn on_app_lifecycle(callback: Box<dyn FnMut(AppLifecyclePhase)>);
        fn on_memory_warning(callback: Box<dyn FnMut()>);
        fn gestures() -> Option<Rc<dyn PlatformGestures>>;
        fn set_menus(menus: Vec<Menu>, keymap: &Keymap);
        fn get_menus() -> Option<Vec<OwnedMenu>>;
        fn set_dock_menu(menu: Vec<MenuItem>, keymap: &Keymap);
        fn perform_dock_menu_action(action: usize);
        fn add_recent_document(path: &Path);
        fn update_jump_list(menus: Vec<MenuItem>, entries: Vec<SmallVec<[PathBuf; 2]>>) -> Task<Vec<SmallVec<[PathBuf; 2]>>>;
        fn on_app_menu_action(callback: Box<dyn FnMut(&dyn Action)>);
        fn on_will_open_app_menu(callback: Box<dyn FnMut()>);
        fn on_validate_app_menu_command(callback: Box<dyn FnMut(&dyn Action) -> bool>);
        fn debug_state() -> serde_json::Value;
        fn thermal_state() -> ThermalState;
        fn on_thermal_state_change(callback: Box<dyn FnMut()>);
        fn prevent_idle_sleep(reason: &str) -> Task<Result<ActivityGuard>>;
        fn power_mode() -> PowerMode;
        fn on_power_mode_change(callback: Box<dyn FnMut()>);
        fn set_app_identity(identifier: &str, name: &str);
        fn show_system_notification(notification: SystemNotification);
        fn dismiss_system_notification(tag: &str) -> Task<()>;
        fn on_system_notification_response(callback: Box<dyn FnMut(SystemNotificationResponse)>);
        fn compositor_name() -> &'static str;
        fn graphical_environment() -> Option<GraphicalEnvironment>;
        fn app_path() -> Result<PathBuf>;
        fn path_for_auxiliary_executable(name: &str) -> Result<PathBuf>;
        fn set_cursor_style(style: CursorStyle);
        fn hide_cursor_until_mouse_moves();
        fn is_cursor_visible() -> bool;
        fn should_auto_hide_scrollbars() -> bool;
        fn read_from_clipboard() -> Option<ClipboardItem>;
        fn write_to_clipboard(item: ClipboardItem);
        fn read_from_clipboard_async() -> Task<Result<Option<ClipboardItem>, ClipboardReadError>>;
        fn read_from_primary() -> Option<ClipboardItem>;
        fn write_to_primary(item: ClipboardItem);
        fn write_credentials(url: &str, username: &str, password: &[u8]) -> Task<Result<()>>;
        fn read_credentials(url: &str) -> Task<Result<Option<(String, Vec<u8>)>>>;
        fn delete_credentials(url: &str) -> Task<Result<()>>;
        fn keyboard_layout() -> Box<dyn PlatformKeyboardLayout>;
        fn keyboard_mapper() -> Rc<dyn PlatformKeyboardMapper>;
        fn on_keyboard_layout_change(callback: Box<dyn FnMut()>);
    }
}
