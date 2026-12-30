//! Route built-in credentials only to their issuing service. Compatibility
//! servers use their own environment variable, including for loopback tests.
use crate::config::{Api, Config, Provider};
use reqwest::Url;
use std::collections::HashMap;

fn origin(value: &str) -> Result<String, String> {
    let u = Url::parse(value).map_err(|_| "服务地址无效 / Invalid endpoint".to_string())?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    if !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.host_str().is_none()
        || !(u.scheme() == "https" || local && u.scheme() == "http")
    {
        return Err("服务地址须使用 HTTPS（本机回环地址除外），不能含凭据、查询或片段 / Use HTTPS without credentials, query or fragment".into());
    }
    Ok(u.origin().ascii_serialization())
}

/// The built-in account form never posts a pasted secret to a configured proxy URL.
pub fn account(p: &Provider, api: Api) -> Result<(), String> {
    let expected = Provider::of(api);
    if p.api != api || p.url.trim_end_matches('/') != expected.url || p.key_env != expected.key_env
    {
        return Err("此表单只连接官方服务。兼容服务请在设置文件中配置独立的 key_env。 / Use a separate key_env for custom endpoints.".into());
    }
    Ok(())
}

pub fn check(cfg: &Config) -> Result<(), String> {
    let mut origins = HashMap::<String, String>::new();
    for api in [Api::OpenAi, Api::DeepSeek] {
        let p = Provider::of(api);
        origins.insert(p.key_env, origin(&p.url)?);
    }
    let mut add = |section: &str, key: &str, url: &str| -> Result<(), String> {
        let current = origin(url).map_err(|e| format!("{section} {e}"))?;
        if origins
            .insert(key.into(), current.clone())
            .is_some_and(|old| old != current)
        {
            return Err(format!(
                "{section} 请为不同服务配置独立的 key_env / Use a separate key_env for each service"
            ));
        }
        Ok(())
    };
    let p = &cfg.provider;
    add("[model]", &p.key_env, &p.url)?;
    if let Some(d) = cfg.duplex() {
        add("[live]", &d.key_env, &d.url)?;
    }
    let t = cfg.transcriber()?;
    add("[transcribe]", &t.key_env, &t.url)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_share_credentials_across_origins() {
        let mut c = Config::delivered();
        check(&c).unwrap();
        account(&c.provider, Api::OpenAi).unwrap();
        for value in [
            "https://example.org/v1",
            "https://api.openai.com.example.org/v1",
            "http://127.0.0.1:8080",
            "https://api.deepseek.com",
            "https://api.openai.com:1234/v1",
            "https://test@api.openai.com/v1",
            "https://api.openai.com/v1?key=PRIVATE",
        ] {
            c.provider.url = value.into();
            assert!(account(&c.provider, Api::OpenAi).is_err());
            assert!(!check(&c).unwrap_err().contains("PRIVATE"));
        }
        c.provider.key_env = "TEST_API_KEY".into();
        c.provider.url = "http://localhost:4551/v1".into();
        check(&c).unwrap();
        c.provider.live = crate::config::GPT_LIVE.into();
        c.live.url = Some("https://another.example/v1".into());
        assert!(check(&c).is_err());
        c.live.key_env = Some("TEST_LIVE_KEY".into());
        check(&c).unwrap();
        c.provider.url = "http://remote.example/".into();
        assert!(check(&c).is_err());
    }
}
