//! Operating-system integration: window opacity, console output, launch at login.

use std::path::PathBuf;

#[cfg(windows)]
mod win {
    #[link(name = "user32")]
    extern "system" {
        pub fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        pub fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        pub fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn AttachConsole(pid: u32) -> i32;
    }
    pub const GWL_EXSTYLE: i32 = -20;
    pub const WS_EX_LAYERED: isize = 0x0008_0000;
    pub const LWA_ALPHA: u32 = 2;
    pub const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
}

/// Release builds are GUI applications on Windows; reattach to the launching terminal so
/// `--help` and `--list-devices` print somewhere.
pub fn attach_console() {
    #[cfg(windows)]
    unsafe {
        win::AttachConsole(win::ATTACH_PARENT_PROCESS);
    }
}

pub fn supports_window_opacity() -> bool {
    cfg!(windows)
}

/// Sets whole-window opacity (0..1) through a layered window.
#[allow(unused_variables)]
pub fn set_window_opacity(handle: raw_window_handle::RawWindowHandle, opacity: f32) {
    #[cfg(windows)]
    if let raw_window_handle::RawWindowHandle::Win32(h) = handle {
        let hwnd = h.hwnd.get();
        let alpha = (opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
        unsafe {
            let style = win::GetWindowLongPtrW(hwnd, win::GWL_EXSTYLE);
            if alpha == 255 {
                if style & win::WS_EX_LAYERED != 0 {
                    win::SetWindowLongPtrW(hwnd, win::GWL_EXSTYLE, style & !win::WS_EX_LAYERED);
                }
            } else {
                if style & win::WS_EX_LAYERED == 0 {
                    win::SetWindowLongPtrW(hwnd, win::GWL_EXSTYLE, style | win::WS_EX_LAYERED);
                }
                win::SetLayeredWindowAttributes(hwnd, 0, alpha, win::LWA_ALPHA);
            }
        }
    }
}

pub fn screenshots_dir() -> PathBuf {
    dirs::picture_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("Graticule")
}

fn exe_path() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn startup_args(profile: &str) -> Vec<String> {
    if profile == "default" {
        Vec::new()
    } else {
        vec!["--config".to_owned(), profile.to_owned()]
    }
}

fn entry_name(profile: &str) -> String {
    if profile == "default" {
        "Graticule".to_owned()
    } else {
        format!("Graticule ({profile})")
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg").args(args).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(target_os = "macos")]
fn launch_agent(profile: &str) -> Option<PathBuf> {
    let id = if profile == "default" { "com.graticule.app".to_owned() } else { format!("com.graticule.app.{}", profile.replace(' ', "-")) };
    Some(dirs::home_dir()?.join("Library/LaunchAgents").join(format!("{id}.plist")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn autostart_file(profile: &str) -> Option<PathBuf> {
    let name =
        if profile == "default" { "graticule.desktop".to_owned() } else { format!("graticule-{}.desktop", profile.replace(' ', "-")) };
    Some(dirs::config_dir()?.join("autostart").join(name))
}

pub fn autostart_enabled(profile: &str) -> bool {
    #[cfg(windows)]
    {
        reg(&["query", RUN_KEY, "/v", &entry_name(profile)]).is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        launch_agent(profile).map(|p| p.exists()).unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        autostart_file(profile).map(|p| p.exists()).unwrap_or(false)
    }
}

pub fn set_autostart(profile: &str, on: bool) -> Result<(), String> {
    let exe = exe_path()?;
    let args = startup_args(profile);
    #[cfg(windows)]
    {
        let name = entry_name(profile);
        if on {
            let mut cmd = format!("\"{}\"", exe.display());
            for a in &args {
                cmd.push_str(&format!(" \"{a}\""));
            }
            reg(&["add", RUN_KEY, "/v", &name, "/t", "REG_SZ", "/d", &cmd, "/f"]).map(|_| ())
        } else {
            reg(&["delete", RUN_KEY, "/v", &name, "/f"]).map(|_| ())
        }
    }
    #[cfg(target_os = "macos")]
    {
        let path = launch_agent(profile).ok_or("No home folder")?;
        if on {
            let mut prog = format!("<string>{}</string>", exe.display());
            for a in &args {
                prog.push_str(&format!("<string>{a}</string>"));
            }
            let label = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "graticule".to_owned());
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array>{prog}</array><key>RunAtLoad</key><true/></dict></plist>\n"
            );
            let parent = path.parent().ok_or("No LaunchAgents folder")?;
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            std::fs::write(&path, plist).map_err(|e| e.to_string())
        } else {
            std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) })
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let path = autostart_file(profile).ok_or("No config folder")?;
        if on {
            let mut exec = format!("\"{}\"", exe.display());
            for a in &args {
                exec.push_str(&format!(" \"{a}\""));
            }
            let entry =
                format!("[Desktop Entry]\nType=Application\nName={}\nExec={exec}\nX-GNOME-Autostart-enabled=true\n", entry_name(profile));
            let parent = path.parent().ok_or("No autostart folder")?;
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            std::fs::write(&path, entry).map_err(|e| e.to_string())
        } else {
            std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) })
        }
    }
}

/// Starts another app window with its own profile.
pub fn spawn_window(profile: &str) -> Result<(), String> {
    let exe = exe_path()?;
    std::process::Command::new(exe).arg("--config").arg(profile).spawn().map(|_| ()).map_err(|e| e.to_string())
}
