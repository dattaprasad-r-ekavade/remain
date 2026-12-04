#![windows_subsystem = "windows"]

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let path = std::env::temp_dir().join("remain-gui.log");
        let _ = std::fs::write(path, format!("{info}"));
    }));
    if let Err(e) = remain::gui::run(remain::fetch::default_providers()) {
        let path = std::env::temp_dir().join("remain-gui.log");
        let _ = std::fs::write(&path, format!("{e}"));
        std::process::exit(1);
    }
}
