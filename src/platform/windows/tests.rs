//! These tests use a scratch registry key, never the user's real PATH.

use super::*;
use winreg::enums::REG_DWORD;

/// A registry key that is deleted when dropped
struct ScratchKey {
    key: RegKey,
    name: String,
}

impl ScratchKey {
    fn new(test: &str) -> Self {
        let name = format!("Software\\pathman-test-{}-{test}", std::process::id());
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&name)
            .unwrap();

        Self { key, name }
    }

    fn with_path(test: &str, value: &str, vtype: RegType) -> Self {
        let scratch = Self::new(test);
        StoredPath {
            value: value.into(),
            vtype,
        }
        .write(&scratch.key)
        .unwrap();

        scratch
    }

    fn add(&self, path: &str, position: Position) -> Result<UpdateType, PathmanError> {
        add_to_key(&self.key, Path::new(path), position)
    }

    #[track_caller]
    fn assert_path(&self, value: &str, vtype: RegType) {
        let raw = self.key.get_raw_value("Path").unwrap();
        assert_eq!(String::from_reg_value(&raw).unwrap(), value);
        assert_eq!(raw.vtype, vtype);
    }
}

impl Drop for ScratchKey {
    fn drop(&mut self) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.name);
    }
}

#[test]
fn it_prepends_and_keeps_an_expandable_path_expandable() {
    let scratch = ScratchKey::with_path("prepend", r"%USERPROFILE%\bin;C:\a", REG_EXPAND_SZ);

    assert_eq!(
        scratch.add(r"C:\new", Position::Start),
        Ok(UpdateType::Success)
    );
    scratch.assert_path(r"C:\new;%USERPROFILE%\bin;C:\a", REG_EXPAND_SZ);
}

#[test]
fn it_appends_and_keeps_an_expandable_path_expandable() {
    let scratch = ScratchKey::with_path("append", r"%USERPROFILE%\bin;C:\a", REG_EXPAND_SZ);

    assert_eq!(
        scratch.add(r"C:\new", Position::End),
        Ok(UpdateType::Success)
    );
    scratch.assert_path(r"%USERPROFILE%\bin;C:\a;C:\new", REG_EXPAND_SZ);
}

#[test]
fn it_keeps_a_plain_string_path_plain() {
    let scratch = ScratchKey::with_path("plain", r"C:\a", REG_SZ);

    assert_eq!(
        scratch.add(r"C:\new", Position::End),
        Ok(UpdateType::Success)
    );
    scratch.assert_path(r"C:\a;C:\new", REG_SZ);
}

#[test]
fn it_creates_the_path_if_it_is_missing() {
    let scratch = ScratchKey::new("missing");

    assert_eq!(
        scratch.add(r"C:\new", Position::Start),
        Ok(UpdateType::Success)
    );
    scratch.assert_path(r"C:\new", REG_EXPAND_SZ);
}

#[test]
fn it_does_not_overwrite_a_path_it_cannot_read() {
    let scratch = ScratchKey::new("unreadable");
    scratch.key.set_value("Path", &42u32).unwrap();

    assert_eq!(
        scratch.add(r"C:\new", Position::Start),
        Err(UnableToReadPathEnvironmentKey)
    );

    let raw = scratch.key.get_raw_value("Path").unwrap();
    assert_eq!(raw.vtype, REG_DWORD);
    assert_eq!(u32::from_reg_value(&raw).unwrap(), 42);
}

#[test]
fn it_does_not_add_a_path_that_is_already_present() {
    let path = r"C:\First;C:\Tools\Bin\;C:\Last";
    let scratch = ScratchKey::with_path("duplicate", path, REG_EXPAND_SZ);

    for duplicate in [r"C:\Tools\Bin", r"c:\tools\bin", "C:/Tools/Bin/"] {
        for position in [Position::Start, Position::End] {
            assert_eq!(
                scratch.add(duplicate, position),
                Ok(UpdateType::AlreadyInPath),
                "{duplicate}"
            );
        }
    }
    scratch.assert_path(path, REG_EXPAND_SZ);
}

#[test]
fn it_adds_a_path_that_only_partially_matches_an_entry() {
    let scratch = ScratchKey::with_path("partial", r"C:\tools\bin", REG_EXPAND_SZ);

    assert_eq!(
        scratch.add(r"C:\tools", Position::End),
        Ok(UpdateType::Success)
    );
    scratch.assert_path(r"C:\tools\bin;C:\tools", REG_EXPAND_SZ);
}
