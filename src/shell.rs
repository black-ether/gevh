//! Find the shell that launched the app, including through a wrapper such as Cargo.

use std::path::{Path, PathBuf};

const SHELL_NAMES: &[&str] = &[
    "pwsh",
    "powershell",
    "cmd",
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ash",
    "ksh",
    "mksh",
    "nu",
    "xonsh",
    "csh",
    "tcsh",
    "elvish",
];

pub fn detected() -> Vec<PathBuf> {
    let mut shells = Vec::new();
    let mut add = |path: PathBuf| {
        if !path.is_absolute() || !path.is_file() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if !path
                .metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
            {
                return;
            }
        }
        if !shells.iter().any(|existing: &PathBuf| {
            if cfg!(windows) {
                label(existing).eq_ignore_ascii_case(&label(&path))
            } else {
                existing.file_name() == path.file_name()
            }
        }) {
            shells.push(path);
        }
    };
    add(executable());
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot").map(PathBuf::from) {
            add(root.join(r"System32\cmd.exe"));
            add(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        }
        for key in [
            "ProgramW6432",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "LOCALAPPDATA",
        ] {
            if let Some(root) = std::env::var_os(key).map(PathBuf::from) {
                add(root.join(r"PowerShell\7\pwsh.exe"));
                add(root.join(r"Git\bin\bash.exe"));
                add(root.join(r"Programs\Git\bin\bash.exe"));
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path).filter(|dir| dir.is_absolute()) {
            for name in SHELL_NAMES {
                #[cfg(windows)]
                {
                    // The legacy Windows bash.exe is a WSL launcher, which can exist without a distro.
                    if *name == "bash" && directory.ends_with("System32") {
                        continue;
                    }
                    add(directory.join(format!("{name}.exe")));
                }
                #[cfg(not(windows))]
                add(directory.join(name));
            }
        }
    }
    #[cfg(unix)]
    if let Ok(registered) = std::fs::read_to_string("/etc/shells") {
        for entry in registered
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('/'))
        {
            add(PathBuf::from(entry));
        }
    }
    shells.sort_by_key(|path| label(path).to_ascii_lowercase());
    shells
}

pub fn label(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

pub fn executable() -> PathBuf {
    launching_shell()
        .or_else(|| {
            std::env::var_os("SHELL")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| {
            PathBuf::from(if cfg!(windows) {
                "powershell.exe"
            } else {
                "/bin/sh"
            })
        })
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn is_shell(path: &Path) -> bool {
    let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
        return false;
    };
    SHELL_NAMES
        .iter()
        .any(|shell| name.eq_ignore_ascii_case(shell))
}

#[cfg(windows)]
fn launching_shell() -> Option<PathBuf> {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // The Win32 functions fill the caller-owned buffers. OwnedHandle closes successful handles.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = HashMap::new();
    let mut found = unsafe { Process32FirstW(snapshot, &mut entry) };
    while found != 0 {
        let length = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = PathBuf::from(OsString::from_wide(&entry.szExeFile[..length]));
        processes.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
        found = unsafe { Process32NextW(snapshot, &mut entry) };
    }

    let mut pid = std::process::id();
    for _ in 0..processes.len() {
        let (parent, _) = processes.get(&pid)?;
        pid = *parent;
        let (_, name) = processes.get(&pid)?;
        if is_shell(name) {
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if process.is_null() {
                return Some(name.clone());
            }
            let _process = unsafe { OwnedHandle::from_raw_handle(process) };
            let mut path = vec![0; 32_768];
            let mut length = path.len() as u32;
            let ok =
                unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) };
            return if ok == 0 {
                Some(name.clone())
            } else {
                Some(PathBuf::from(OsString::from_wide(&path[..length as usize])))
            };
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn launching_shell() -> Option<PathBuf> {
    let mut pid = std::process::id();
    while pid > 1 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, fields) = stat.rsplit_once(')')?;
        pid = fields.split_whitespace().nth(1)?.parse().ok()?;
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            if is_shell(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn launching_shell() -> Option<PathBuf> {
    let mut pid = std::process::id();
    while pid > 1 {
        // BSD ps prints the executable name with comm, without the command's arguments.
        let output = std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "ppid=", "-o", "comm="])
            .output()
            .ok()?;
        let (parent, command) = std::str::from_utf8(&output.stdout)
            .ok()?
            .trim()
            .split_once(char::is_whitespace)?;
        if pid != std::process::id() {
            let command = PathBuf::from(command.trim_start());
            if is_shell(&command) {
                return Some(command);
            }
        }
        pid = parent.parse().ok()?;
    }
    None
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn launching_shell() -> Option<PathBuf> {
    None
}
