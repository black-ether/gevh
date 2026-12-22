//! Centralized gevh persistent application-data path resolution.
//!
//! Defaults live under `<home>/.gev/gevh/`, using the same home precedence as
//! gev: non-empty `HOME`, then `USERPROFILE`, then `HOMEDRIVE` + `HOMEPATH`.
//! Resolution is independent of the working directory and `GEV_CONFIG_DIR`,
//! never creates directories, and keeps legacy platform paths only as
//! read-fallback candidates when a new-location file is absent.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

const GEV_DIR: &str = ".gev";
const GEVH_DIR: &str = "gevh";

/// Environment override for the shared temporary-artifact root.
pub(crate) const TMP_DIR_ENV: &str = "GEV_TMP_DIR";
/// Owner component under the shared temporary-artifact root.
pub(crate) const TMP_OWNER: &str = "gevh";
/// Test-fixture purpose component under the gevh owner.
pub(crate) const TMP_TESTS: &str = "tests";
/// Short-lived runtime purpose component under the gevh owner.
pub(crate) const TMP_RUNTIME: &str = "runtime";

/// Resolved canonical paths for gevh's persistent application data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationDataPaths {
    pub root: PathBuf,
    pub appearance: PathBuf,
    pub shortcuts: PathBuf,
    pub layout: PathBuf,
    pub notes: PathBuf,
    pub terminal_recordings: PathBuf,
}

/// Resolved gevh-owned temporary artifact roots following the shared
/// `<GEV_TMP_DIR or ~/.gev/tmp>/<owner>/<purpose>/<artifact>` convention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemporaryArtifactPaths {
    pub root: PathBuf,
    pub owner_root: PathBuf,
    pub tests: PathBuf,
    pub runtime: PathBuf,
}

/// Preference files with a legacy read fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferenceKind {
    Appearance,
    Shortcuts,
    Layout,
}

impl PreferenceKind {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Appearance => "appearance.conf",
            Self::Shortcuts => "shortcuts.conf",
            Self::Layout => "layout.conf",
        }
    }
}

fn get_non_empty(get: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<OsString> {
    get(key).filter(|value| !value.is_empty())
}

/// Resolve the home directory with gev's convention: `HOME`, then
/// `USERPROFILE`, then `HOMEDRIVE` + `HOMEPATH`. Empty values are unset.
pub(crate) fn resolve_home(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(home) = get_non_empty(&get, "HOME") {
        return Some(PathBuf::from(home));
    }
    if let Some(home) = get_non_empty(&get, "USERPROFILE") {
        return Some(PathBuf::from(home));
    }
    let drive = get_non_empty(&get, "HOMEDRIVE")?;
    let path = get_non_empty(&get, "HOMEPATH")?;
    let mut home = PathBuf::from(drive);
    home.push(path);
    Some(home)
}

/// Canonical application-data root for a concrete home:
/// `<absolute home>/.gev/gevh`.
///
/// The home must already be absolute so resolution never depends on the
/// process working directory. No directories are created here.
pub(crate) fn app_data_paths_for_home(home: &Path) -> io::Result<ApplicationDataPaths> {
    if !home.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "home directory must be absolute for gevh application data: {}",
                home.display()
            ),
        ));
    }
    let root = std::path::absolute(home)?.join(GEV_DIR).join(GEVH_DIR);
    Ok(ApplicationDataPaths {
        appearance: root.join("appearance.conf"),
        shortcuts: root.join("shortcuts.conf"),
        layout: root.join("layout.conf"),
        notes: root.join("notes"),
        terminal_recordings: root.join("terminal-recordings"),
        root,
    })
}

pub(crate) fn application_data_paths_with(
    get: impl Fn(&str) -> Option<OsString>,
) -> io::Result<ApplicationDataPaths> {
    let home = resolve_home(&get).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "cannot resolve a home directory for gevh application data",
        )
    })?;
    app_data_paths_for_home(&home)
}

/// Resolve gevh's temporary-artifact roots from an environment lookup.
/// `GEV_TMP_DIR`, when set and non-empty, replaces `<home>/.gev/tmp` while
/// the `gevh/tests` and `gevh/runtime` ownership layout stays intact.
/// Resolution creates nothing.
pub(crate) fn temporary_paths_with(
    get: impl Fn(&str) -> Option<OsString>,
) -> io::Result<TemporaryArtifactPaths> {
    let root = match get_non_empty(&get, TMP_DIR_ENV) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let data = application_data_paths_with(&get)?;
            let gev_root = data.root.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "cannot resolve the shared .gev temporary root",
                )
            })?;
            gev_root.join("tmp")
        }
    };
    let owner_root = root.join(TMP_OWNER);
    Ok(TemporaryArtifactPaths {
        tests: owner_root.join(TMP_TESTS),
        runtime: owner_root.join(TMP_RUNTIME),
        owner_root,
        root,
    })
}

fn env_get(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

/// Resolve default application-data paths from the process environment.
pub fn application_data_paths() -> io::Result<ApplicationDataPaths> {
    application_data_paths_with(env_get)
}

/// Previous platform application-data directory for gevh:
/// `%APPDATA%\gevh` on Windows, `~/Library/Application Support/gevh` on macOS,
/// and `$XDG_CONFIG_HOME/gevh` or `~/.config/gevh` on other platforms.
///
/// Relative or empty roots are ignored so fallback reads stay independent of
/// the working directory.
pub(crate) fn legacy_app_data_dir(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let directory = if cfg!(windows) {
        get_non_empty(&get, "APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        get_non_empty(&get, "HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        get_non_empty(&get, "XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| get_non_empty(&get, "HOME").map(|home| PathBuf::from(home).join(".config")))
    }?;
    directory.is_absolute().then(|| directory.join(GEVH_DIR))
}

/// Ordered preference read candidates: the new canonical path first, then
/// existing legacy locations. Saving always uses the first (canonical) path.
pub(crate) fn preference_candidates_for(
    paths: &ApplicationDataPaths,
    legacy_dir: Option<&Path>,
    kind: PreferenceKind,
) -> Vec<PathBuf> {
    let current = match kind {
        PreferenceKind::Appearance => &paths.appearance,
        PreferenceKind::Shortcuts => &paths.shortcuts,
        PreferenceKind::Layout => &paths.layout,
    };
    let mut candidates = vec![current.clone()];
    let Some(legacy) = legacy_dir else {
        return candidates;
    };
    match kind {
        PreferenceKind::Appearance => {
            candidates.push(legacy.join("appearance.conf"));
            if let Some(parent) = legacy.parent() {
                candidates.push(parent.join("gev-pro").join("appearance.conf"));
            }
        }
        PreferenceKind::Shortcuts => candidates.push(legacy.join("shortcuts.conf")),
        PreferenceKind::Layout => {
            candidates.push(legacy.join("layout.conf"));
            candidates.push(legacy.join("execution-layout.conf"));
        }
    }
    candidates
}

/// Ordered read candidates for a preference file using the current process
/// environment for legacy discovery.
pub fn preference_candidates(paths: &ApplicationDataPaths, kind: PreferenceKind) -> Vec<PathBuf> {
    let legacy = legacy_app_data_dir(env_get);
    preference_candidates_for(paths, legacy.as_deref(), kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(label: &str) -> crate::temp::TestDir {
        crate::temp::TestDir::new(label)
    }

    fn os(value: &str) -> Option<OsString> {
        Some(OsString::from(value))
    }

    #[test]
    fn home_resolution_matches_gev_priority_including_empty_values() {
        assert_eq!(
            resolve_home(|key| match key {
                "HOME" => os("/home"),
                "USERPROFILE" => os("/profile"),
                "HOMEDRIVE" => os("C:"),
                "HOMEPATH" => os("\\Users\\gev"),
                _ => None,
            }),
            Some(PathBuf::from("/home"))
        );
        assert_eq!(
            resolve_home(|key| match key {
                "HOME" => os(""),
                "USERPROFILE" => os("/profile"),
                _ => None,
            }),
            Some(PathBuf::from("/profile"))
        );
        assert_eq!(
            resolve_home(|key| match key {
                "HOMEDRIVE" => os("C:"),
                "HOMEPATH" => os("\\Users\\gev"),
                _ => None,
            }),
            {
                let mut expected = PathBuf::from("C:");
                expected.push("\\Users\\gev");
                Some(expected)
            }
        );
        assert_eq!(resolve_home(|_| None), None);
    }

    #[test]
    fn canonical_paths_live_under_gev_gevh_without_creating_directories() {
        let base = temp_base("canonical");
        let home = base.join("home");
        let absolute_home = std::path::absolute(&home).unwrap();
        let paths = app_data_paths_for_home(&home).unwrap();
        let expected_root = absolute_home.join(".gev").join("gevh");
        assert_eq!(paths.root, expected_root);
        assert_eq!(paths.appearance, expected_root.join("appearance.conf"));
        assert_eq!(paths.shortcuts, expected_root.join("shortcuts.conf"));
        assert_eq!(paths.layout, expected_root.join("layout.conf"));
        assert_eq!(paths.notes, expected_root.join("notes"));
        assert_eq!(
            paths.terminal_recordings,
            expected_root.join("terminal-recordings")
        );
        assert!(
            !paths.root.exists(),
            "path resolution must not create directories"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn resolution_uses_gev_home_priority_and_ignores_gev_config_dir() {
        let base = temp_base("env");
        let home = base.join("home");
        let gev_config = base.join("config");
        let resolved = application_data_paths_with(|key| match key {
            "HOME" => Some(home.clone().into_os_string()),
            "GEV_CONFIG_DIR" => Some(gev_config.clone().into_os_string()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            resolved.root,
            std::path::absolute(&home)
                .unwrap()
                .join(".gev")
                .join("gevh")
        );
        assert!(!resolved.root.starts_with(&gev_config));
        assert!(!resolved.root.exists());

        let fallback = application_data_paths_with(|key| match key {
            "USERPROFILE" => Some(home.clone().into_os_string()),
            "GEV_CONFIG_DIR" => Some(gev_config.clone().into_os_string()),
            _ => None,
        })
        .unwrap();
        assert_eq!(fallback.root, resolved.root);

        let missing = application_data_paths_with(|_| None).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        let relative = application_data_paths_with(|key| match key {
            "HOME" => os("relative-home"),
            _ => None,
        })
        .unwrap_err();
        assert_eq!(relative.kind(), io::ErrorKind::InvalidInput);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_directory_matches_the_previous_platform_location() {
        let base = temp_base("legacy-root");
        let root = std::path::absolute(&base).unwrap();
        let legacy = legacy_app_data_dir(|key| match key {
            "APPDATA" if cfg!(windows) => Some(root.clone().into_os_string()),
            "XDG_CONFIG_HOME" if !cfg!(windows) && !cfg!(target_os = "macos") => {
                Some(root.clone().into_os_string())
            }
            "HOME" if cfg!(target_os = "macos") => Some(root.clone().into_os_string()),
            _ => None,
        })
        .unwrap();
        let expected = if cfg!(windows) {
            root.join("gevh")
        } else if cfg!(target_os = "macos") {
            root.join("Library/Application Support").join("gevh")
        } else {
            root.join("gevh")
        };
        assert_eq!(legacy, expected);

        let home_fallback = legacy_app_data_dir(|key| match key {
            "APPDATA" => None,
            "XDG_CONFIG_HOME" => Some(OsString::new()),
            "HOME" => Some(root.clone().into_os_string()),
            _ => None,
        });
        if cfg!(windows) {
            assert_eq!(home_fallback, None);
        } else if cfg!(target_os = "macos") {
            assert_eq!(
                home_fallback,
                Some(root.join("Library/Application Support").join("gevh"))
            );
        } else {
            assert_eq!(home_fallback, Some(root.join(".config").join("gevh")));
        }
        assert_eq!(legacy_app_data_dir(|_| os("relative")), None);
    }

    #[test]
    fn preference_candidates_prefer_new_location_and_keep_existing_fallbacks() {
        let base = temp_base("candidates");
        let home = base.join("home");
        let paths = app_data_paths_for_home(&home).unwrap();
        let legacy = base.join("appdata").join("gevh");

        let appearance =
            preference_candidates_for(&paths, Some(&legacy), PreferenceKind::Appearance);
        assert_eq!(
            appearance,
            vec![
                paths.appearance.clone(),
                legacy.join("appearance.conf"),
                legacy
                    .parent()
                    .unwrap()
                    .join("gev-pro")
                    .join("appearance.conf"),
            ]
        );
        let shortcuts = preference_candidates_for(&paths, Some(&legacy), PreferenceKind::Shortcuts);
        assert_eq!(
            shortcuts,
            vec![paths.shortcuts.clone(), legacy.join("shortcuts.conf")]
        );
        let layout = preference_candidates_for(&paths, Some(&legacy), PreferenceKind::Layout);
        assert_eq!(
            layout,
            vec![
                paths.layout.clone(),
                legacy.join("layout.conf"),
                legacy.join("execution-layout.conf"),
            ]
        );
        assert_eq!(
            preference_candidates_for(&paths, None, PreferenceKind::Appearance),
            vec![paths.appearance.clone()]
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn temporary_roots_follow_gev_owner_purpose_layout_and_override() {
        let base = temp_base("tmp");
        let home = base.join("home");
        let resolved = temporary_paths_with(|key| match key {
            "HOME" => Some(home.clone().into_os_string()),
            "GEV_TMP_DIR" => None,
            _ => None,
        })
        .unwrap();
        let expected_root = std::path::absolute(&home).unwrap().join(".gev").join("tmp");
        assert_eq!(resolved.root, expected_root);
        assert_eq!(resolved.owner_root, expected_root.join("gevh"));
        assert_eq!(resolved.tests, expected_root.join("gevh").join("tests"));
        assert_eq!(resolved.runtime, expected_root.join("gevh").join("runtime"));
        assert!(!resolved.root.exists());
        let persistent = app_data_paths_for_home(&home).unwrap();
        assert!(!persistent.root.starts_with(&resolved.root));
        assert!(!persistent.terminal_recordings.starts_with(&resolved.root));
        assert!(!resolved.tests.starts_with(&persistent.root));
        assert!(!resolved.runtime.starts_with(&persistent.root));

        let scratch = base.join("scratch");
        let overridden = temporary_paths_with(|key| match key {
            "HOME" => Some(home.clone().into_os_string()),
            "GEV_TMP_DIR" => Some(scratch.clone().into_os_string()),
            _ => None,
        })
        .unwrap();
        assert_eq!(overridden.root, scratch);
        assert_eq!(overridden.tests, scratch.join("gevh").join("tests"));
        assert_eq!(overridden.runtime, scratch.join("gevh").join("runtime"));
        assert!(!overridden.root.exists());

        let blank = temporary_paths_with(|key| match key {
            "HOME" => Some(home.clone().into_os_string()),
            "GEV_TMP_DIR" => Some(OsString::new()),
            _ => None,
        })
        .unwrap();
        assert_eq!(blank, resolved);
        assert_eq!(
            temporary_paths_with(|_| None).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let _ = std::fs::remove_dir_all(base);
    }
}
