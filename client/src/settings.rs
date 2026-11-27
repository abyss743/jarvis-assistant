//! The window's own settings, and starting JARVIS from the window.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn default_dir() -> String {
    if cfg!(windows) { r"F:\AI\jarvis".to_string() } else { ".".to_string() }
}

fn default_python() -> String {
    // pythonw has no console window. For a conda environment, put its full path in
    // jarvis-ui.json, e.g. C:\Users\you\anaconda3\envs\jarvis\pythonw.exe
    if cfg!(windows) { "pythonw".to_string() } else { "python3".to_string() }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Folder that contains jarvis.py.
    #[serde(default = "default_dir")]
    pub jarvis_dir: String,
    /// The Python that runs jarvis.py.
    #[serde(default = "default_python")]
    pub python: String,
    /// Start JARVIS automatically when this window opens and JARVIS is not running.
    #[serde(default)]
    pub launch_jarvis_on_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { jarvis_dir: default_dir(), python: default_python(), launch_jarvis_on_open: false }
    }
}

/// Settings live next to the program (jarvis-ui.json). Override with JARVIS_UI_SETTINGS.
pub fn settings_path() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_UI_SETTINGS") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("jarvis-ui.json")))
        .unwrap_or_else(|| PathBuf::from("jarvis-ui.json"))
}

impl Settings {
    /// Missing or unreadable files give the defaults, so the window always starts.
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("could not save {}: {e}", path.display()))
    }
}

#[cfg(windows)]
fn detach(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP: no console flash, and closing this
    // window does not take JARVIS down with it.
    cmd.creation_flags(0x0800_0000 | 0x0000_0200)
}

#[cfg(not(windows))]
fn detach(cmd: &mut Command) -> &mut Command {
    cmd
}

/// Start `jarvis.py` in the background. Returns an error message that is fit to show.
pub fn start_jarvis(settings: &Settings) -> Result<(), String> {
    let dir = PathBuf::from(&settings.jarvis_dir);
    if !dir.join("jarvis.py").is_file() {
        return Err(format!(
            "jarvis.py not found in {}. Set jarvis_dir in {}",
            dir.display(),
            settings_path().display()
        ));
    }
    let mut cmd = Command::new(&settings.python);
    cmd.arg("jarvis.py")
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut cmd)
        .spawn()
        .map(|_child| ()) // dropping the handle leaves JARVIS running
        .map_err(|e| {
            format!(
                "could not run '{}': {e}. Set python in {} to the full path of your jarvis environment's pythonw.exe",
                settings.python,
                settings_path().display()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jarvis-settings-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_gives_defaults() {
        let s = Settings::load(Path::new("no/such/file.json"));
        assert_eq!(s, Settings::default());
        assert!(!s.launch_jarvis_on_open);
    }

    #[test]
    fn broken_file_gives_defaults_instead_of_crashing() {
        let dir = temp_dir("broken");
        let p = dir.join("s.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn partial_files_fill_in_the_rest() {
        let dir = temp_dir("partial");
        let p = dir.join("s.json");
        std::fs::write(&p, r#"{"launch_jarvis_on_open": true}"#).unwrap();
        let s = Settings::load(&p);
        assert!(s.launch_jarvis_on_open);
        assert_eq!(s.python, Settings::default().python);
        assert_eq!(s.jarvis_dir, Settings::default().jarvis_dir);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("roundtrip");
        let p = dir.join("s.json");
        let s = Settings { jarvis_dir: "D:\\x".into(), python: "C:\\py\\pythonw.exe".into(), launch_jarvis_on_open: true };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert!(Settings::default().save(&dir.join("no/such/dir/s.json")).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn starting_jarvis_without_jarvis_py_explains_itself() {
        let dir = temp_dir("nojarvis");
        let s = Settings { jarvis_dir: dir.display().to_string(), ..Settings::default() };
        let err = start_jarvis(&s).unwrap_err();
        assert!(err.contains("jarvis.py not found"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_missing_python_is_reported_with_advice() {
        let dir = temp_dir("nopython");
        std::fs::write(dir.join("jarvis.py"), "").unwrap();
        let s = Settings { jarvis_dir: dir.display().to_string(), python: "definitely-not-python".into(), launch_jarvis_on_open: false };
        let err = start_jarvis(&s).unwrap_err();
        assert!(err.contains("could not run") && err.contains("pythonw.exe"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(not(windows))]
    #[test]
    fn it_really_launches_the_script_in_the_right_folder() {
        let dir = temp_dir("launch");
        std::fs::write(dir.join("jarvis.py"), "import os; open('started.txt','w').write(os.getcwd())").unwrap();
        let s = Settings { jarvis_dir: dir.display().to_string(), python: "python3".into(), launch_jarvis_on_open: false };
        start_jarvis(&s).expect("spawn");
        let marker = dir.join("started.txt");
        for _ in 0..50 {
            if marker.exists() && std::fs::metadata(&marker).map(|m| m.len() > 0).unwrap_or(false) { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let cwd = std::fs::read_to_string(&marker).expect("the script ran");
        assert_eq!(std::fs::canonicalize(cwd).unwrap(), std::fs::canonicalize(&dir).unwrap());
        std::fs::remove_dir_all(dir).ok();
    }
}
