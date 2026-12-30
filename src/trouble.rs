//! What went wrong, in the few words the user can do something with, and what they can press then. The whole text of an error goes to the
//! terminal and the log.
use crate::config::Api;
use crate::ui::t;

/// What the user is told. Whatever is none of these keeps the words of the place where it happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// The key is not accepted.
    Key(Api),
    /// A restricted key lacks a permission required by this endpoint.
    Scope(Api),
    /// There is no money left on the account.
    Money(Api),
    /// What the ChatGPT plan allows is used up.
    Used,
    /// The ChatGPT account has to be connected anew.
    Login,
    /// Too many requests at once, or too much is asked of the service by everybody.
    Busy(Api),
    /// The service is not offered where the user is.
    Region(Api),
    /// This computer has no connection to the internet.
    Offline,
    /// It has, but the service does not answer.
    Unreachable(Api),
    /// The microphone delivers silence.
    Silent,
    /// It cannot be opened, or there is none.
    NoMic,
    /// Nothing usable came from the model, again and again.
    Lost,
    /// The user has set how much may be spent.
    Budget,
}

/// What a press on the button beside the words does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cure {
    /// Open the settings on this page.
    Settings(&'static str),
    /// Open this address in the browser.
    Web(&'static str),
    /// Try once more.
    Again,
}

impl Trouble {
    /// What stands behind the text of an error. `api`: whose service was asked. None: it is something else.
    pub fn of(error: &str, api: Api) -> Option<Self> {
        let low = error.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
        // a number that stands alone, and not one inside an id
        let code = |n: &str| low.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == n);
        Some(match () {
            _ if has(&["订阅额度已用完", "usage_limit"]) => Self::Used,
            _ if has(&["login", "已退出登录", "登录被拒绝"]) => Self::Login,
            _ if has(&["insufficient_quota", "credit_balance", "spend_limit", "insufficient balance", "exceeded your current quota", "billing_hard_limit", "余额不足"]) || code("402") => Self::Money(api),
            _ if has(&["country, region", "unsupported_country"]) => Self::Region(api),
            _ if has(&["missing_scope", "missing scopes:", "missing required scope"]) => Self::Scope(api),
            _ if has(&["invalid_api_key", "incorrect api key", "authentication fails", "已在设置中断开", "不是有效的 key"]) || code("401") => Self::Key(api),
            _ if has(&["rate_limit", "overloaded", "server is busy", "server_error"]) || ["429", "500", "502", "503", "529"].iter().any(|n| code(n)) => Self::Busy(api),
            _ if has(&["error sending request", "dns", "connect", "timed out", "os error", "超时", "连接", "中断", "无响应"]) => {
                if online() { Self::Unreachable(api) } else { Self::Offline }
            }
            _ => return None,
        })
    }

    /// Asking again does not help: the user has to do something first.
    pub fn lasts(self) -> bool {
        matches!(self, Self::Key(_) | Self::Scope(_) | Self::Money(_) | Self::Used | Self::Login | Self::Region(_))
    }

    pub fn text(self) -> String {
        let who = |a: Api| if a == Api::DeepSeek { "DeepSeek" } else { "OpenAI" };
        match self {
            Self::Key(a) => format!("{} {}", who(a), t("API Key 无效", "API key is invalid")),
            Self::Scope(a) => format!("{} {}", who(a), t("API Key 权限不足", "API key lacks permissions")),
            Self::Money(a) => t(format!("{} 余额不足", who(a)), format!("{} balance is empty", who(a))),
            Self::Used => t("ChatGPT 额度已用完", "ChatGPT usage limit reached").into(),
            Self::Login => t("ChatGPT 登录已失效", "ChatGPT sign-in has expired").into(),
            Self::Busy(a) => t(format!("{} 繁忙", who(a)), format!("{} is busy", who(a))),
            Self::Region(a) => t(format!("{} 在当前地区不可用", who(a)), format!("{} isn’t available here", who(a))),
            Self::Offline => t("网络未连接", "No internet connection").into(),
            Self::Unreachable(a) => t(format!("无法连接 {}", who(a)), format!("Can’t reach {}", who(a))),
            Self::Silent => t("麦克风没有声音", "No sound from the microphone").into(),
            Self::NoMic => t("无法使用麦克风", "The microphone can’t be used").into(),
            Self::Lost => t("未能完成", "Couldn’t finish").into(),
            Self::Budget => t("已达到费用上限", "Spending limit reached").into(),
        }
    }

    pub fn cure(self) -> Option<Cure> {
        Some(match self {
            Self::Key(_) | Self::Scope(_) | Self::Login | Self::Region(_) => Cure::Settings("account"),
            Self::Money(Api::DeepSeek) => Cure::Web("pay-deepseek"),
            Self::Money(_) => Cure::Web("pay-api"),
            Self::Used => Cure::Web("usage"),
            Self::Busy(_) | Self::Offline | Self::Unreachable(_) | Self::Lost => Cure::Again,
            Self::Silent | Self::NoMic => Cure::Settings("speak"),
            Self::Budget => return None,
        })
    }

    /// What stands on the button.
    pub fn button(self) -> &'static str {
        match (self, self.cure()) {
            (Self::Money(_), _) => t("充值", "Top up"),
            (_, Some(Cure::Settings(_))) => t("设置", "Settings"),
            (_, Some(Cure::Web(_))) => t("查看", "View"),
            (_, Some(Cure::Again)) => t("重试", "Try again"),
            (_, None) => "",
        }
    }
}

/// Whether Windows has a connection to anywhere.
#[cfg(target_os="macos")]
fn online() -> bool { cfg!(test) || crate::mac::online() }
#[cfg(windows)]
fn online() -> bool {
    #[link(name = "wininet")]
    unsafe extern "system" {
        fn InternetGetConnectedState(flags: *mut u32, reserved: u32) -> i32;
    }
    // tests must not depend on where they run
    cfg!(test) || unsafe { InternetGetConnectedState(&mut 0, 0) } != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_scope_is_neither_a_bad_key_nor_a_transient_network_error() {
        for msg in ["HTTP 401: missing_scope", "Missing scopes: api.decisions.write", "connection closed: missing required scope"] {
            let error = Trouble::of(msg, Api::OpenAi).unwrap();
            assert_eq!(error, Trouble::Scope(Api::OpenAi));
            assert!(error.lasts());
            assert_eq!(error.cure(), Some(Cure::Settings("account")));
        }
    }

    #[test]
    fn errors_are_told_apart() {
        use Api::{DeepSeek, OpenAi};
        for (text, api, what) in [
            (r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided","code":"invalid_api_key"}}"#, OpenAi, Some(Trouble::Key(OpenAi))),
            (r#"HTTP 401 Unauthorized: {"error":{"message":"Authentication Fails"}}"#, DeepSeek, Some(Trouble::Key(DeepSeek))),
            (r#"HTTP 402 Payment Required: {"error":{"message":"Insufficient Balance"}}"#, DeepSeek, Some(Trouble::Money(DeepSeek))),
            (r#"HTTP 429 Too Many Requests: {"error":{"code":"insufficient_quota"}}"#, OpenAi, Some(Trouble::Money(OpenAi))),
            (r#"HTTP 429 Too Many Requests: {"error":{"code":"rate_limit_exceeded"}}"#, OpenAi, Some(Trouble::Busy(OpenAi))),
            (r#"HTTP 403 Forbidden: {"error":{"code":"unsupported_country_region_territory"}}"#, OpenAi, Some(Trouble::Region(OpenAi))),
            ("HTTP 503 Service Unavailable: ", DeepSeek, Some(Trouble::Busy(DeepSeek))),
            ("error sending request for url (https://api.deepseek.com/chat/completions)", DeepSeek, Some(Trouble::Unreachable(DeepSeek))),
            ("请求超时", OpenAi, Some(Trouble::Unreachable(OpenAi))),
            ("ChatGPT 订阅额度已用完，或达到为本程序设置的上限：https://x", OpenAi, Some(Trouble::Used)),
            ("凭据续期失败", OpenAi, None),
            // part of an id
            ("no such thing: req_a401f4290", OpenAi, None),
            ("无法识别的动作 jump", OpenAi, None),
        ] {
            assert_eq!(Trouble::of(text, api), what, "{text}");
        }
    }

    #[test]
    fn the_words_fit_beside_the_ball() {
        for w in [Trouble::Key(Api::DeepSeek), Trouble::Scope(Api::OpenAi), Trouble::Region(Api::OpenAi), Trouble::Silent, Trouble::Budget] {
            assert!(w.text().chars().count() < 40 && !w.text().contains(['。', '，']));
            assert_eq!(w.cure().is_none(), w.button().is_empty());
        }
    }
}
