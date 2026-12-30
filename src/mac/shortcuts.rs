//! The Mac event tap supports ANSI hardware codes, function keys up to F20,
//! right Option or Control and the two side buttons. Preserve double Escape.
use crate::keys::{Combo, ESC, Hold, modifier, to_hold};

pub fn validate(toggle: &str, confirm: &str, talk: &str) -> Result<(), String> {
    let one = |name: &str, value: &str| -> Result<Combo, String> {
        let combo = Combo::parse(value)
            .map_err(|_| format!("[hotkeys] {name} = {value} 含有未知按键 / Unknown key"))?;
        let Some(vk) = combo.main() else {
            return Err(format!(
                "[hotkeys] {name} 需要一个主键 / One non-modifier key required"
            ));
        };
        if matches!(vk, ESC | 0x84..=0x87 | 0x2c | 0x5d | 0x13 | 0x91) {
            return Err(format!(
                "[hotkeys] {name} 在 Mac 不可用。保留双 Esc 急停 / Unsupported or reserved key"
            ));
        }
        if combo.mods == 0 && !crate::keys::spare(vk) {
            return Err(format!(
                "[hotkeys] {name} 不能占用日常输入，请加修饰键 / Add a modifier"
            ));
        }
        for system in [
            "cmd+q",
            "cmd+tab",
            "cmd+space",
            "ctrl+cmd+q",
            "cmd+option+esc",
        ] {
            if combo.same(&Combo::parse(system).unwrap()) {
                return Err(format!(
                    "[hotkeys] {name} 与系统快捷键 {system} 冲突 / Reserved system shortcut"
                ));
            }
        }
        Ok(combo)
    };
    let t = one("toggle", toggle)?;
    let c = one("confirm", confirm)?;
    if t.same(&c) {
        return Err(
            "[hotkeys] 启停与确认不能相同 / Session and approval shortcuts must differ".into(),
        );
    }
    match to_hold(talk) {
        None => {
            return Err(
                "[hotkeys] 请使用右 Option、右 Control、F1–F20 或鼠标侧键 / Unsupported talk key"
                    .into(),
            );
        }
        Some(Hold::Key(vk))
            if modifier(vk) == 0 && (t.main() == Some(vk) || c.main() == Some(vk)) =>
        {
            return Err(
                "[hotkeys] 说话键不能兼作启停或确认的主键 / Talk key conflicts with a shortcut"
                    .into(),
            );
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_shortcuts_are_distinct_representable_and_preserve_escape() {
        assert!(
            validate(
                "control+option+command+s",
                "ctrl+option+cmd+enter",
                "right_option"
            )
            .is_ok()
        );
        assert!(validate("f13", "cmd+f14", "mouse5").is_ok());
        for args in [
            ("cmd+q", "f15", "right_alt"),
            ("esc", "cmd+y", "f8"),
            ("a", "ctrl+y", "f8"),
            ("f24", "cmd+y", "f8"),
            ("cmd+x", "command+x", "f8"),
            ("f8", "ctrl+y", "f8"),
            ("ctrl+f8", "cmd+y", "printscreen"),
            ("f12", "cmd+space", "right_ctrl"),
        ] {
            assert!(validate(args.0, args.1, args.2).is_err(), "{args:?}");
        }
    }
}
