use anyhow::{Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
/// Write into the same directory, never follow a stale staging-file symlink
/// and never leave the previous version partially overwritten.
pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(parent)?;
    let name = format!(
        ".sayhand-{}-{:016x}.part",
        std::process::id(),
        u64::from_ne_bytes(crate::wincrypt::random::<8>())
    );
    let temp = parent.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.with_context(|| format!("无法写入 {}", path.display()))
}
/// Explicit CLI diagnostic. No application credential or existing item is read.
pub fn keychain_test() -> Result<()> {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    const SERVICE: &str = "app.sayhand.mac.selftest";
    let id = format!(
        "probe-{:032x}",
        u128::from_ne_bytes(crate::wincrypt::random::<16>())
    );
    let secret = crate::wincrypt::random::<32>();
    set_generic_password(SERVICE, &id, &secret)?;
    let back = get_generic_password(SERVICE, &id);
    delete_generic_password(SERVICE, &id)?;
    anyhow::ensure!(back? == secret, "Keychain round trip failed");
    anyhow::ensure!(
        get_generic_password(SERVICE, &id).is_err_and(|e| e.code() == -25300),
        "Keychain test item still exists"
    );
    println!("Keychain self-test: created, matched and removed a private temporary item");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn mac_private_files_replace_symlinks_not_their_targets() {
        let dir = std::env::temp_dir().join(format!("sayhand-private-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.toml");
        let other = dir.join("unrelated");
        fs::write(&other, b"not ours").unwrap();
        symlink(&other, &p).unwrap();
        save(&p, b"new settings").unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"not ours");
        assert_eq!(fs::read(&p).unwrap(), b"new settings");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
