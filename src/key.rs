//! API keys: the one entered in the settings window, then the environment of the process, then the user's environment in the registry, then a
//! .env file beside the settings. A key lives only in memory. The type has no Debug/Display, so it cannot end up in a log by accident.
use anyhow::{Context, Result, bail};
use reqwest::header::HeaderValue;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
#[cfg(windows)]
use windows::core::{HSTRING, w};

#[derive(Clone)]
pub struct Key(String);

impl Key {
    /// `name`: the variable it is in. `env_file`: where to look for it last; the file may be missing.
    pub fn load(name: &str, env_file: &Path) -> Result<Self> {
        // A locked or unreadable saved credential must not silently switch to a
        // different identity from the environment or a file.
        match Safe::usual().map(|s|s.read(name)).transpose()?.flatten() {
            Some(v) if v.is_empty() => bail!("{name} 已在设置中断开"),
            Some(v) => return Self::from(name, &v),
            None => {}
        }
        let set = |v: &String| !v.trim().is_empty();
        let found = match std::env::var(name).ok().filter(set).or_else(|| from_registry(name).filter(set)) {
            Some(v) => Some(v),
            None if env_file.exists() => in_file(&crate::prompts::read_text(env_file)?, name).filter(set),
            None => None,
        };
        Self::from(name, &found.with_context(|| format!("缺少 {name}：设置同名环境变量，或写入 {}", env_file.display()))?)
    }

    #[cfg(target_os="macos")]
    pub fn profile(&self) -> [u8;32] {
        crate::wincrypt::sha256(self.0.as_bytes())
    }

    pub fn from(name: &str, s: &str) -> Result<Self> {
        let s = s.trim();
        // something else was on the clipboard, or the name of another variable is in the settings
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_graphic()) {
            bail!("{name} 的内容不是有效的 key");
        }
        Ok(Self(s.into()))
    }

    pub fn bearer(&self) -> HeaderValue {
        let mut v = HeaderValue::from_str(&format!("Bearer {}", self.0)).expect("key has invalid characters");
        v.set_sensitive(true);
        v
    }

    /// Strip the key, and anything that looks like one, from text that came back from outside.
    pub fn redact(&self, s: &str) -> String {
        let s = s.replace(&self.0, "[key]");
        regex::Regex::new(r"sk-[A-Za-z0-9_\-*.]+").unwrap().replace_all(&s, "[key]").into_owned()
    }

    #[cfg(test)]
    pub fn fake(s: &str) -> Self {
        Self(s.into())
    }
}

/// The keys entered in the settings window, each in a file of its own that only this Windows user on this machine can read.
pub struct Safe(PathBuf);

impl Safe {
    pub fn usual() -> Option<Self> {
        #[cfg(target_os="macos")]
        return crate::mac::home().map(Self);
        #[cfg(windows)]
        Some(Self(PathBuf::from(std::env::var_os("USERPROFILE")?).join(concat!(".", env!("CARGO_PKG_NAME")))))
    }

    /// Other things that belong to the user and not to one version of the program are here as well.
    #[cfg(windows)]
    pub fn folder(&self) -> &Path {
        &self.0
    }

    fn valid_name(name: &str) -> bool {
        !name.eq_ignore_ascii_case("chatgpt") && !name.is_empty() && name.len() <= 192 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.dat"))
    }

    /// Empty: the user does not want this key any more, wherever else it is.
    fn read(&self,name:&str)->Result<Option<String>> {
        if !Self::valid_name(name) {bail!("无效的密钥名称")}
        let bytes=match std::fs::read(self.file(name)) {
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            result=>result?
        };
        #[cfg(target_os="macos")]
        let plain = crate::wincrypt::unseal_for(name.as_bytes(), &bytes).context("不能读取此账号凭据，请重新连接")?;
        #[cfg(windows)]
        let plain=crate::wincrypt::unseal(&bytes).context("不能读取已保存的凭据")?;
        Ok(Some(String::from_utf8(plain).map_err(|_|anyhow::anyhow!("无效的凭据编码"))?))
    }

    pub fn put(&self, name: &str, key: &str) -> Result<()> {
        if !Self::valid_name(name) {bail!("无效的密钥名称")}
        std::fs::create_dir_all(&self.0)?;
        #[cfg(windows)]
        let sealed=crate::wincrypt::seal(key.trim().as_bytes())?;
        #[cfg(target_os="macos")]
        let sealed=crate::wincrypt::seal_for(name.as_bytes(),key.trim().as_bytes())?;
        #[cfg(target_os="macos")]
        return crate::mac::storage::save(&self.file(name),&sealed);
        #[cfg(windows)]
        {
            let part = self.file(name).with_extension("part");
            std::fs::write(&part, sealed)?;
            std::fs::rename(&part, self.file(name)).with_context(|| format!("无法写入 {}", self.file(name).display()))
        }
    }

    /// Forget it. If it is somewhere else as well, that one does not count either.
    pub fn cut(&self, name: &str, env_file: &Path) -> Result<()> {
        if !Self::valid_name(name) {bail!("无效的密钥名称")}
        if let Err(error) = std::fs::remove_file(self.file(name)) && error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
        if Key::load(name, env_file).is_ok() { self.put(name, "") } else { Ok(()) }
    }
}

/// The user's environment as it is now, even if this process started before the variable was set.
#[cfg(target_os="macos")]
fn from_registry(_: &str) -> Option<String> { None }
#[cfg(windows)]
fn from_registry(name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let kinds = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), &HSTRING::from(name), kinds, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    (rc.0 == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2)]).trim_end_matches('\0').into())
}

/// NAME=value, one to a line. Quotes around the value, `export` and lines that start with # are allowed.
fn in_file(text: &str, name: &str) -> Option<String> {
    let lines = text.lines().map(str::trim).filter(|l| !l.starts_with('#'));
    let (_, v) = lines.filter_map(|l| l.strip_prefix("export ").unwrap_or(l).split_once('=')).filter(|(k, _)| k.trim() == name).last()?;
    let v = v.trim();
    let quoted = ['"', '\''].iter().find_map(|q| v.strip_prefix(*q)?.strip_suffix(*q));
    Some(quoted.unwrap_or(v).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatever_else_was_on_the_clipboard_is_no_key() {
        assert!(Key::from("K", " abc-123\r\n").is_ok_and(|k| k.0 == "abc-123"));
        for s in ["", " ", "粘贴 key", "a b", "a\nb"] {
            let e = Key::from("K", s).err().unwrap().to_string();
            assert!(e.contains('K') && (s.trim().is_empty() || !e.contains(s)), "{e}");
        }
    }

    #[test]
    fn a_file_beside_the_settings_is_enough() {
        let path = std::env::temp_dir().join(format!("sayhand-env-{}", std::process::id()));
        let name = "SAYHAND_NO_SUCH_KEY";
        let e = Key::load(name, &path).err().unwrap().to_string();
        assert!(e.contains(name) && e.contains("sayhand-env-"), "{e}");
        std::fs::write(&path, format!("\u{feff}# {name}=no\r\nOTHER=x\r\nexport {name} = \"abc-1\"\r\n")).unwrap();
        assert_eq!(Key::load(name, &path).ok().unwrap().0, "abc-1");
        std::fs::write(&path, format!("{name}=\n")).unwrap();
        assert!(Key::load(name, &path).is_err(), "the empty line of the example counts as missing");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn what_was_entered_is_kept_where_nobody_can_read_it() {
        let safe = Safe(std::env::temp_dir().join(format!("sayhand-safe-{}", std::process::id())));
        assert_eq!(safe.read("K").unwrap(), None);
        safe.put("K", " sk-entered-here\r\n").unwrap();
        assert_eq!(safe.read("K").unwrap().as_deref(), Some("sk-entered-here"));
        assert!(!std::fs::read(safe.file("K")).unwrap().windows(7).any(|w| w == b"entered"));
        safe.put("K", "").unwrap();
        assert_eq!(safe.read("K").unwrap().as_deref(), Some(""), "cut, which is more than never entered");
        assert!(safe.put("../escape", "no").is_err());
        std::fs::write(safe.file("K"),b"not a credential").unwrap();
        assert!(safe.read("K").is_err());
        std::fs::remove_dir_all(&safe.0).unwrap();
    }

    #[test]
    fn redacts() {
        let k = Key::fake("secret-value");
        assert_eq!(k.redact("a secret-value b sk-proj-Ab_1*** c"), "a [key] b [key] c");
        assert!(!format!("{:?}", k.bearer()).contains("secret"));
    }
}
