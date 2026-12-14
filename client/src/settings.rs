//! The window's own settings, and finding and starting JARVIS.
//!
//! Everything is automatic by default: the window looks for `jarvis.py` next to itself, finds
//! a conda environment called `jarvis`, and, once JARVIS has been started by hand a single time,
//! JARVIS tells the window where it lives and the window remembers.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Folder that contains jarvis.py. Empty means "find it".
    #[serde(default)]
    pub jarvis_dir: String,
    /// The Python that runs jarvis.py. Empty means "find it".
    #[serde(default)]
    pub python: String,
    /// Start JARVIS automatically when this window opens and JARVIS is not running.
    #[serde(default = "yes")]
    pub launch_jarvis_on_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { jarvis_dir: String::new(), python: String::new(), launch_jarvis_on_open: true }
    }
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
}

/// Settings live next to the program (jarvis-ui.json). Override with JARVIS_UI_SETTINGS.
pub fn settings_path() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_UI_SETTINGS") {
        return PathBuf::from(p);
    }
    exe_dir().map(|d| d.join("jarvis-ui.json")).unwrap_or_else(|| PathBuf::from("jarvis-ui.json"))
}

/// Where the output of a JARVIS started by this window is kept.
pub fn launch_log_path() -> PathBuf {
    exe_dir()
        .map(|d| d.join("jarvis-launch.log"))
        .unwrap_or_else(|| std::env::temp_dir().join("jarvis-launch.log"))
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

// ---------------------------------------------------------------- finding JARVIS

/// Folders that might hold jarvis.py, best first.
pub fn jarvis_dir_candidates(settings: &Settings, exe_dir: Option<&Path>, env_dir: Option<&str>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = env_dir.filter(|d| !d.trim().is_empty()) {
        v.push(PathBuf::from(d.trim()));
    }
    if !settings.jarvis_dir.trim().is_empty() {
        v.push(PathBuf::from(settings.jarvis_dir.trim()));
    }
    if let Some(e) = exe_dir {
        v.push(e.join("assistant"));
        v.push(e.to_path_buf());
        // Running from the repository: target/release/jarvis-ui.exe sits below assistant/.
        for up in e.ancestors().skip(1).take(3) {
            v.push(up.join("assistant"));
        }
    }
    v
}

pub fn find_jarvis_dir(settings: &Settings, exe_dir: Option<&Path>, env_dir: Option<&str>) -> Result<PathBuf, String> {
    let candidates = jarvis_dir_candidates(settings, exe_dir, env_dir);
    candidates
        .iter()
        .find(|d| d.join("jarvis.py").is_file())
        .cloned()
        .ok_or_else(|| {
            let tried: Vec<String> = candidates.iter().map(|c| c.display().to_string()).collect();
            format!(
                "jarvis.py was not found (looked in: {}). Start JARVIS yourself once with \
                 'python jarvis.py' and this window will remember where it is, or set \"jarvis_dir\" in {}",
                tried.join(", "),
                settings_path().display()
            )
        })
}

const CONDA_ROOTS: [&str; 6] = ["anaconda3", "miniconda3", "Anaconda3", "Miniconda3", "miniforge3", "mambaforge"];

/// Pythons that might run JARVIS, best first. A conda environment called `jarvis` is the
/// convention in the README.
pub fn python_candidates(
    settings: &Settings,
    env_python: Option<&str>,
    conda_prefix: Option<&Path>,
    home: Option<&Path>,
    program_data: Option<&Path>,
) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = env_python.filter(|p| !p.trim().is_empty()) {
        v.push(PathBuf::from(p.trim()));
    }
    if !settings.python.trim().is_empty() {
        v.push(PathBuf::from(settings.python.trim()));
    }
    if let Some(c) = conda_prefix {
        v.push(c.join("pythonw.exe"));
        v.push(c.join("python.exe"));
    }
    for base in [home, program_data].into_iter().flatten() {
        for root in CONDA_ROOTS {
            for exe in ["pythonw.exe", "python.exe"] {
                v.push(base.join(root).join("envs").join("jarvis").join(exe));
            }
        }
    }
    v
}

/// The first candidate that exists, falling back to `pythonw` on the PATH.
pub fn pick_python(candidates: &[PathBuf], exists: impl Fn(&Path) -> bool) -> PathBuf {
    candidates
        .iter()
        .find(|c| c.is_absolute() && exists(c))
        .or_else(|| candidates.iter().find(|c| !c.is_absolute()))
        .cloned()
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "pythonw" } else { "python3" }))
}

pub fn find_python(settings: &Settings) -> PathBuf {
    let home = std::env::var("USERPROFILE").ok().or_else(|| std::env::var("HOME").ok()).map(PathBuf::from);
    let program_data = std::env::var("ProgramData").ok().map(PathBuf::from);
    let conda = std::env::var("CONDA_PREFIX").ok().map(PathBuf::from);
    let env_python = std::env::var("JARVIS_PYTHON").ok();
    let candidates = python_candidates(settings, env_python.as_deref(), conda.as_deref(), home.as_deref(), program_data.as_deref());
    pick_python(&candidates, |p| p.is_file())
}

/// A conda environment's python needs its own folders on PATH to find its DLLs when it is
/// started without `conda activate`.
pub fn conda_path(python: &Path, old_path: &str) -> Option<String> {
    let env = python.parent()?;
    if !env.join("conda-meta").is_dir() {
        return None;
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    let lib = env.join("Library");
    let parts = [
        env.to_path_buf(),
        lib.join("mingw-w64").join("bin"),
        lib.join("usr").join("bin"),
        lib.join("bin"),
        env.join("Scripts"),
    ];
    let mut out: Vec<String> = parts.iter().map(|p| p.display().to_string()).collect();
    out.push(old_path.to_string());
    Some(out.join(&sep.to_string()))
}

/// Once JARVIS is running it reports where it lives and which Python runs it. Returns updated
/// settings if the window should remember something new.
pub fn remember(settings: &Settings, base_dir: &str, python: &str, exists: impl Fn(&Path) -> bool) -> Option<Settings> {
    let mut next = settings.clone();
    if !base_dir.trim().is_empty() && Path::new(base_dir).join("jarvis.py").is_file() {
        next.jarvis_dir = base_dir.trim().to_string();
    }
    if !python.trim().is_empty() {
        let p = Path::new(python.trim());
        // pythonw.exe runs without a console window, so prefer it when it sits next to python.exe.
        let windowless = p.with_file_name("pythonw.exe");
        let chosen = if p.file_name().map(|n| n.eq_ignore_ascii_case("python.exe")).unwrap_or(false) && exists(&windowless) {
            windowless
        } else {
            p.to_path_buf()
        };
        next.python = chosen.display().to_string();
    }
    (next != *settings).then_some(next)
}

// ---------------------------------------------------------------- starting JARVIS

#[cfg(windows)]
fn detach(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP: no console window, and closing this
    // window does not take JARVIS down with it.
    cmd.creation_flags(0x0800_0000 | 0x0000_0200)
}

#[cfg(not(windows))]
fn detach(cmd: &mut Command) -> &mut Command {
    cmd
}

/// A JARVIS started by this window.
pub struct Launch {
    pub child: Child,
    pub log_path: PathBuf,
    pub command: String,
}

/// The last few lines of a log, for showing why a start failed.
pub fn log_tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Start `jarvis.py` with no window. Its output goes to `log_path` so a crash is never silent.
pub fn start_jarvis_with(settings: &Settings, exe_dir: Option<&Path>, log_path: &Path) -> Result<Launch, String> {
    let dir = find_jarvis_dir(settings, exe_dir, std::env::var("JARVIS_DIR").ok().as_deref())?;
    let python = find_python(settings);
    let log = std::fs::File::create(log_path).map_err(|e| format!("could not create {}: {e}", log_path.display()))?;
    let command = format!("{} -u jarvis.py  (in {})", python.display(), dir.display());
    {
        use std::io::Write;
        let mut header = log.try_clone().map_err(|e| e.to_string())?;
        let _ = writeln!(header, "[window] starting: {command}");
    }
    let mut cmd = Command::new(&python);
    cmd.args(["-u", "jarvis.py"])
        .current_dir(&dir)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    if let Some(path) = conda_path(&python, &std::env::var("PATH").unwrap_or_default()) {
        cmd.env("PATH", path);
    }
    detach(&mut cmd).spawn().map(|child| Launch { child, log_path: log_path.to_path_buf(), command }).map_err(|e| {
        format!(
            "could not run '{}': {e}. Start JARVIS yourself once with 'python jarvis.py' and this window \
             will remember the right Python, or set \"python\" in {} to your environment's pythonw.exe",
            python.display(),
            settings_path().display()
        )
    })
}

pub fn start_jarvis(settings: &Settings) -> Result<Launch, String> {
    start_jarvis_with(settings, exe_dir().as_deref(), &launch_log_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jarvis-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_are_automatic_and_start_jarvis_with_the_window() {
        let s = Settings::default();
        assert!(s.launch_jarvis_on_open, "the window starts JARVIS by default");
        assert!(s.jarvis_dir.is_empty() && s.python.is_empty());
    }

    #[test]
    fn missing_or_broken_files_give_defaults() {
        assert_eq!(Settings::load(Path::new("no/such/file.json")), Settings::default());
        let dir = temp_dir("broken");
        let p = dir.join("s.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn partial_and_older_files_still_load() {
        let dir = temp_dir("partial");
        let p = dir.join("s.json");
        std::fs::write(&p, r#"{"launch_jarvis_on_open": false}"#).unwrap();
        assert!(!Settings::load(&p).launch_jarvis_on_open);
        std::fs::write(&p, r#"{"jarvis_dir": "D:\\j", "python": "pythonw"}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.jarvis_dir.as_str(), s.python.as_str(), s.launch_jarvis_on_open), ("D:\\j", "pythonw", true));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("roundtrip");
        let p = dir.join("s.json");
        let s = Settings { jarvis_dir: "D:\\x".into(), python: "C:\\py\\pythonw.exe".into(), launch_jarvis_on_open: false };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert!(Settings::default().save(&dir.join("no/such/dir/s.json")).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn folder_candidates_come_in_a_sensible_order() {
        let s = Settings { jarvis_dir: "D:\\mine".into(), ..Settings::default() };
        let c = jarvis_dir_candidates(&s, Some(Path::new("/app/bin/release")), Some("/from/env"));
        assert_eq!(c[0], PathBuf::from("/from/env"));
        assert_eq!(c[1], PathBuf::from("D:\\mine"));
        assert_eq!(c[2], PathBuf::from("/app/bin/release/assistant"));
        assert_eq!(c[3], PathBuf::from("/app/bin/release"));
        assert!(c.contains(&PathBuf::from("/app/bin/assistant")), "repository layout is searched too");
    }

    #[test]
    fn the_jarvis_folder_is_found_next_to_the_program() {
        let root = temp_dir("find");
        std::fs::create_dir_all(root.join("assistant")).unwrap();
        std::fs::write(root.join("assistant").join("jarvis.py"), "").unwrap();
        let found = find_jarvis_dir(&Settings::default(), Some(&root), None).unwrap();
        assert_eq!(found, root.join("assistant"));
        // an explicit setting that does not exist is skipped, not fatal
        let s = Settings { jarvis_dir: "/definitely/not/here".into(), ..Settings::default() };
        assert_eq!(find_jarvis_dir(&s, Some(&root), None).unwrap(), root.join("assistant"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_missing_jarvis_py_explains_what_to_do() {
        let root = temp_dir("nofind");
        let err = find_jarvis_dir(&Settings::default(), Some(&root), None).unwrap_err();
        assert!(err.contains("jarvis.py was not found") && err.contains("python jarvis.py") && err.contains("jarvis-ui.json"), "{err}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn python_candidates_search_conda_environments_called_jarvis() {
        let c = python_candidates(&Settings::default(), None, None, Some(Path::new("C:/Users/me")), Some(Path::new("C:/ProgramData")));
        assert!(c.contains(&PathBuf::from("C:/Users/me/anaconda3/envs/jarvis/pythonw.exe")));
        assert!(c.contains(&PathBuf::from("C:/Users/me/miniconda3/envs/jarvis/python.exe")));
        assert!(c.contains(&PathBuf::from("C:/ProgramData/anaconda3/envs/jarvis/pythonw.exe")));
        let first_pythonw = c.iter().position(|p| p.ends_with("pythonw.exe")).unwrap();
        let first_python = c.iter().position(|p| p.ends_with("python.exe")).unwrap();
        assert!(first_pythonw < first_python, "the windowless one is preferred");
    }

    #[test]
    fn explicit_choices_beat_guesses() {
        let s = Settings { python: "E:/py/pythonw.exe".into(), ..Settings::default() };
        let c = python_candidates(&s, Some("F:/override/python.exe"), Some(Path::new("G:/envs/jarvis")), Some(Path::new("C:/Users/me")), None);
        assert_eq!(c[0], PathBuf::from("F:/override/python.exe"));
        assert_eq!(c[1], PathBuf::from("E:/py/pythonw.exe"));
        assert_eq!(c[2], PathBuf::from("G:/envs/jarvis/pythonw.exe"));
    }

    #[test]
    fn pick_python_takes_the_first_that_exists_or_falls_back_to_path() {
        // "/a/x" is not an absolute path on Windows (no drive letter), so build real absolute
        // paths from the temp folder, which is absolute on every system.
        let base = std::env::temp_dir();
        let a = base.join("a").join("pythonw");
        let b = base.join("b").join("pythonw");
        let c = vec![a.clone(), b.clone(), PathBuf::from("pythonw")];
        assert_eq!(pick_python(&c, |p| p == b.as_path()), b);
        assert_eq!(pick_python(&c, |_| false), PathBuf::from("pythonw"), "a bare name is left for the PATH");
        assert!(!pick_python(&[], |_| false).as_os_str().is_empty());
    }

    #[test]
    fn conda_environments_get_their_dll_folders_on_the_path() {
        let env = temp_dir("conda");
        std::fs::create_dir_all(env.join("conda-meta")).unwrap();
        let python = env.join("pythonw.exe");
        let path = conda_path(&python, "OLD").unwrap();
        assert!(path.starts_with(&env.display().to_string()));
        assert!(path.contains("Library") && path.contains("Scripts") && path.ends_with("OLD"));
        let plain = temp_dir("plain");
        assert_eq!(conda_path(&plain.join("python.exe"), "OLD"), None, "ordinary installs are left alone");
        std::fs::remove_dir_all(env).ok();
        std::fs::remove_dir_all(plain).ok();
    }

    #[test]
    fn the_window_remembers_what_jarvis_reports() {
        let dir = temp_dir("remember");
        std::fs::write(dir.join("jarvis.py"), "").unwrap();
        let python = dir.join("python.exe");
        let windowless = dir.join("pythonw.exe");
        let next = remember(&Settings::default(), &dir.display().to_string(), &python.display().to_string(), |p| p == windowless).unwrap();
        assert_eq!(next.jarvis_dir, dir.display().to_string());
        assert_eq!(next.python, windowless.display().to_string(), "python.exe becomes the windowless pythonw.exe");
        assert_eq!(remember(&next, &dir.display().to_string(), &python.display().to_string(), |p| p == windowless), None, "nothing new, nothing saved");
        let next = remember(&Settings::default(), "/no/such/dir", "", |_| false);
        assert_eq!(next, None, "a folder without jarvis.py is not remembered");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn log_tail_shows_the_end() {
        let dir = temp_dir("tail");
        let p = dir.join("l.log");
        std::fs::write(&p, "one\n\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(log_tail(&p, 2), "three\nfour");
        assert_eq!(log_tail(&p, 99), "one\ntwo\nthree\nfour");
        assert_eq!(log_tail(&dir.join("nope.log"), 3), "");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn starting_without_jarvis_py_explains_itself() {
        let root = temp_dir("nojarvis");
        let err = start_jarvis_with(&Settings::default(), Some(&root), &root.join("l.log")).err().unwrap();
        assert!(err.contains("jarvis.py was not found"), "{err}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_missing_python_is_reported_with_advice() {
        let root = temp_dir("nopython");
        std::fs::write(root.join("jarvis.py"), "").unwrap();
        let s = Settings { python: "definitely-not-python".into(), ..Settings::default() };
        let err = start_jarvis_with(&s, Some(&root), &root.join("l.log")).err().unwrap();
        assert!(err.contains("could not run") && err.contains("python jarvis.py"), "{err}");
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(not(windows))]
    fn wait_for(child: &mut Child) -> std::process::ExitStatus {
        for _ in 0..100 {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the launched script never finished");
    }

    #[cfg(not(windows))]
    #[test]
    fn it_launches_in_the_right_folder_with_utf8_and_logs_the_output() {
        let root = temp_dir("launch");
        std::fs::write(
            root.join("jarvis.py"),
            "import os, sys\nprint('hello from jarvis', os.getcwd())\nprint('utf8:', os.environ.get('PYTHONUTF8'))\nprint('to stderr', file=sys.stderr)\n",
        )
        .unwrap();
        let s = Settings { python: "python3".into(), ..Settings::default() };
        let log = root.join("launch.log");
        let mut launch = start_jarvis_with(&s, Some(&root), &log).expect("spawn");
        assert!(wait_for(&mut launch.child).success());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("[window] starting:"), "{text}");
        assert!(text.contains("hello from jarvis"), "{text}");
        assert!(text.contains("utf8: 1"), "{text}");
        assert!(text.contains("to stderr"), "errors are captured too: {text}");
        let cwd = text.lines().find(|l| l.starts_with("hello from jarvis")).unwrap().trim_start_matches("hello from jarvis ").to_string();
        assert_eq!(std::fs::canonicalize(cwd).unwrap(), std::fs::canonicalize(&root).unwrap());
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(not(windows))]
    #[test]
    fn a_crashing_jarvis_leaves_its_error_in_the_log() {
        let root = temp_dir("crash");
        std::fs::write(root.join("jarvis.py"), "import module_that_does_not_exist\n").unwrap();
        let s = Settings { python: "python3".into(), ..Settings::default() };
        let log = root.join("launch.log");
        let mut launch = start_jarvis_with(&s, Some(&root), &log).expect("spawn");
        let status = wait_for(&mut launch.child);
        assert!(!status.success());
        let tail = log_tail(&log, 5);
        assert!(tail.contains("ModuleNotFoundError"), "the reason is visible: {tail}");
        std::fs::remove_dir_all(root).ok();
    }
}
