//! "Open this window when I log in" (Windows). Uses the standard per-user startup entry,
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Run, through the built-in `reg` tool, so
//! it needs no administrator rights and no extra libraries.

use std::path::Path;

pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "JarvisUI";

pub fn add_args(exe: &Path) -> Vec<String> {
    vec![
        "add".into(),
        RUN_KEY.into(),
        "/v".into(),
        VALUE_NAME.into(),
        "/t".into(),
        "REG_SZ".into(),
        "/d".into(),
        format!("\"{}\"", exe.display()), // quoted, so paths with spaces work
        "/f".into(),
    ]
}

pub fn remove_args() -> Vec<String> {
    vec!["delete".into(), RUN_KEY.into(), "/v".into(), VALUE_NAME.into(), "/f".into()]
}

pub fn query_args() -> Vec<String> {
    vec!["query".into(), RUN_KEY.into(), "/v".into(), VALUE_NAME.into()]
}

#[cfg(windows)]
fn run_reg(args: &[String]) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    Command::new("reg")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .output()
        .map(|o| o.status.success())
        .map_err(|e| format!("could not run reg.exe: {e}"))
}

#[cfg(not(windows))]
fn run_reg(_args: &[String]) -> Result<bool, String> {
    Err("starting at login is only supported on Windows".to_string())
}

pub fn is_enabled() -> bool {
    run_reg(&query_args()).unwrap_or(false)
}

pub fn set_enabled(on: bool, exe: &Path) -> Result<(), String> {
    let ok = if on { run_reg(&add_args(exe))? } else {
        // Removing something that is not there is fine.
        run_reg(&remove_args())? || !is_enabled()
    };
    if ok { Ok(()) } else { Err("Windows refused the startup change".to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_command_adds_a_quoted_path_to_the_per_user_run_key() {
        let args = add_args(&PathBuf::from(r"C:\Program Files\Jarvis UI\jarvis-ui.exe"));
        assert_eq!(args[0], "add");
        assert_eq!(args[1], r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run");
        assert!(args.contains(&"JarvisUI".to_string()));
        let data = &args[args.iter().position(|a| a == "/d").unwrap() + 1];
        assert!(data.starts_with('"') && data.ends_with('"') && data.contains("Jarvis UI"), "{data}");
        assert_eq!(args.last().unwrap(), "/f", "overwrite without prompting");
    }

    #[test]
    fn it_never_touches_the_machine_wide_key() {
        for args in [add_args(Path::new("x.exe")), remove_args(), query_args()] {
            assert!(args.iter().any(|a| a.starts_with("HKCU")), "{args:?}");
            assert!(!args.iter().any(|a| a.starts_with("HKLM")), "{args:?}");
        }
    }

    #[test]
    fn remove_and_query_target_only_our_value() {
        assert_eq!(remove_args(), vec!["delete", RUN_KEY, "/v", "JarvisUI", "/f"]);
        assert_eq!(query_args(), vec!["query", RUN_KEY, "/v", "JarvisUI"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_says_it_is_windows_only() {
        assert!(!is_enabled());
        assert!(set_enabled(true, Path::new("x")).unwrap_err().contains("Windows"));
    }
}
