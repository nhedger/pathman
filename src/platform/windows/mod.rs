#[cfg(test)]
mod tests;

use crate::UpdateType;
use crate::error::PathmanError;
use crate::error::PathmanError::{
    UnableToOpenEnvironmentKey, UnableToReadPathEnvironmentKey, UnableToWritePathEnvironmentKey,
};
use crate::platform::PathUpdater;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use winreg::enums::{
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ, RegType,
};
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue};

/// How long each top-level window gets to handle the environment change.
const BROADCAST_TIMEOUT_MS: u32 = 5000;

/// Path Updater for Windows
pub struct WindowsPathUpdater;

/// Where to insert the new entry in PATH
#[derive(Clone, Copy)]
enum Position {
    Start,
    End,
}

/// The PATH value stored in the registry
struct StoredPath {
    value: OsString,

    /// The registry type of the value, which must survive updates: Windows only
    /// expands variables such as `%USERPROFILE%` in `REG_EXPAND_SZ` values.
    vtype: RegType,
}

impl StoredPath {
    /// Reads PATH from the given registry key.
    ///
    /// Only a missing value is treated as an empty PATH. Any other failure is
    /// returned, as carrying on would overwrite the entries we could not read.
    fn read(env_key: &RegKey) -> Result<Self, PathmanError> {
        match env_key.get_raw_value("Path") {
            Ok(raw) if matches!(raw.vtype, REG_SZ | REG_EXPAND_SZ) => Ok(Self {
                value: OsString::from_reg_value(&raw)
                    .map_err(|_| UnableToReadPathEnvironmentKey)?,
                vtype: raw.vtype,
            }),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self {
                value: OsString::new(),
                vtype: REG_EXPAND_SZ,
            }),
            _ => Err(UnableToReadPathEnvironmentKey),
        }
    }

    /// Writes PATH to the given registry key, keeping its registry type.
    fn write(self, env_key: &RegKey) -> Result<(), PathmanError> {
        let bytes: Vec<u8> = self
            .value
            .encode_wide()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();

        env_key
            .set_raw_value(
                "Path",
                &RegValue {
                    bytes: bytes.into(),
                    vtype: self.vtype,
                },
            )
            .map_err(|_| UnableToWritePathEnvironmentKey)
    }

    /// Determines if the given path is already an entry of PATH.
    fn contains(&self, path: &OsStr) -> bool {
        let path = normalize(&path.to_string_lossy());

        self.value
            .to_string_lossy()
            .split(';')
            .any(|entry| normalize(entry) == path)
    }

    /// Inserts the given path at the given position.
    fn insert(&mut self, path: &OsStr, position: Position) {
        if self.value.is_empty() {
            self.value = path.to_owned();
            return;
        }

        let (first, last) = match position {
            Position::Start => (path, self.value.as_os_str()),
            Position::End => (self.value.as_os_str(), path),
        };

        let mut value = first.to_owned();
        value.push(";");
        value.push(last);
        self.value = value;
    }
}

/// Normalizes a path for comparison, ignoring case, the kind of slash and
/// trailing slashes.
fn normalize(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Adds the given path to the PATH value stored in the given registry key.
fn add_to_key(
    env_key: &RegKey,
    path: &Path,
    position: Position,
) -> Result<UpdateType, PathmanError> {
    let path = path.as_os_str();
    let mut stored = StoredPath::read(env_key)?;

    if stored.contains(path) {
        return Ok(UpdateType::AlreadyInPath);
    }

    stored.insert(path, position);
    stored.write(env_key)?;

    Ok(UpdateType::Success)
}

/// Adds the given path to the current user's PATH.
fn add_to_user_path(path: &Path, position: Position) -> Result<UpdateType, PathmanError> {
    let env_key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags("Environment", KEY_QUERY_VALUE | KEY_SET_VALUE)
        .map_err(|_| UnableToOpenEnvironmentKey)?;

    let update = add_to_key(&env_key, path, position)?;

    if update == UpdateType::Success {
        broadcast_environment_change();
    }

    Ok(update)
}

/// Tells running programs, such as Explorer, to reload their environment so that
/// newly opened terminals see the updated PATH.
///
/// This is best effort: PATH has already been saved, and a window that does not
/// respond must not turn the update into a failure.
fn broadcast_environment_change() {
    let environment: Vec<u16> = "Environment\0".encode_utf16().collect();

    // SAFETY: `environment` is a null-terminated UTF-16 string that outlives this
    // synchronous call, and a null result pointer is allowed.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            environment.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            BROADCAST_TIMEOUT_MS,
            null_mut(),
        );
    }
}

impl PathUpdater for WindowsPathUpdater {
    fn prepend<P: AsRef<Path>>(path: P, _: Option<&str>) -> Result<UpdateType, PathmanError> {
        add_to_user_path(path.as_ref(), Position::Start)
    }

    fn append<P: AsRef<Path>>(path: P, _: Option<&str>) -> Result<UpdateType, PathmanError> {
        add_to_user_path(path.as_ref(), Position::End)
    }
}
