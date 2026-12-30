//! Explicit user-initiated model-list diagnostic. No inference, microphone,
//! desktop, profile, automatic fallback, response text or credentials in output.
use crate::{
    config::{AuthMode, Config},
    ui::t,
};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};

#[derive(Deserialize)]
struct Catalog {
    data: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    id: String,
}

fn report(cfg: &Config, body: &[u8]) -> Result<String> {
    let catalog: Catalog = serde_json::from_slice(body).map_err(|_| {
        anyhow::anyhow!(t(
            "服务没有返回兼容的模型清单",
            "This service did not return a compatible model list"
        ))
    })?;
    let ids: HashSet<String> = catalog.data.into_iter().map(|m| m.id).collect();
    let p = &cfg.provider;
    let mut lines = vec![format!(
        "{} {}",
        t(
            "API 已连接。清单中的模型数量",
            "Connected. Models in the catalog"
        ),
        ids.len()
    )];
    let mut check = |label: &str, model: &str, url: &str, env: &str| {
        if model.is_empty() {
            return;
        }
        let state = if url.trim_end_matches('/') != p.url.trim_end_matches('/') || env != p.key_env
        {
            t("使用另一项服务，未查询", "Separate service, unchecked")
        } else if ids.contains(model) {
            t("已列出", "Listed")
        } else {
            t("未列出", "Not listed")
        };
        // Only print locally configured model ids in a conservative character set.
        let name = if model.len() <= 90
            && model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/:".contains(&b))
        {
            model
        } else {
            t("自定义模型", "Custom model")
        };
        lines.push(format!("{label} · {name}    {state}"));
    };
    check(t("视觉", "Vision"), &p.model, &p.url, &p.key_env);
    if let Some(live) = cfg.duplex() {
        check(
            t("实时语音", "Live speech"),
            &live.model,
            &live.url,
            &live.key_env,
        );
        check(
            t("语音判断", "Speech decision"),
            &live.decide,
            &live.url,
            &live.key_env,
        );
    } else if let Ok(tr) = cfg.transcriber() {
        check(
            t("流式转写", "Streaming"),
            &tr.streaming_model,
            &tr.url,
            &tr.key_env,
        );
        check(
            t("整段转写", "Transcription"),
            &tr.model,
            &tr.url,
            &tr.key_env,
        );
    }
    lines.push(t("\n仅比对清单。未列出的模型仍可能可用。尚未验证额度、图像、工具调用或转写效果。", "\nCatalog check only. Unlisted models may still be available. Quota, vision, tools and transcription remain untested.").into());
    Ok(lines.join("\n"))
}

pub async fn run(cfg: &Config) -> Result<String> {
    let p = &cfg.provider;
    ensure!(
        p.auth == AuthMode::ApiKey,
        t(
            "当前使用订阅登录。可用 models 命令查询订阅模型。",
            "Use models without --api for a subscription."
        )
    );
    super::endpoints::check(cfg).map_err(anyhow::Error::msg)?;
    let key = cfg.key(&p.key_env).map_err(|_| {
        anyhow::anyhow!(t(
            "没有可用的 API 密钥。请到「设置与账号」连接所选服务。",
            "Connect this API in Settings & accounts first."
        ))
    })?;
    let mut response = crate::vision::client()?
        .get(p.at("models"))
        .header(reqwest::header::AUTHORIZATION, key.bearer())
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|_| {
            anyhow::anyhow!(t(
                "无法连接模型清单服务，请检查网络和代理",
                "Cannot reach the model catalog. Check your connection or proxy."
            ))
        })?;
    let status = response.status();
    if !status.is_success() {
        let reason = match status.as_u16() {
            401 | 403 => t(
                "请检查密钥和项目权限",
                "Check the key and project permissions",
            ),
            429 => t(
                "请求受限，请稍后重试并核对额度",
                "Rate limited. Check quota and try later.",
            ),
            _ => t("无法查询此服务的模型清单", "Model list unavailable"),
        };
        bail!("HTTP {} · {reason}", status.as_u16());
    }
    let mut data = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!(t("模型清单读取中断", "Catalog transfer interrupted")))?
    {
        ensure!(
            data.len() + chunk.len() <= 2 * 1024 * 1024,
            t(
                "模型清单过大，已停止读取",
                "Model catalog exceeds the size limit"
            )
        );
        data.extend_from_slice(&chunk);
    }
    report(cfg, &data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_catalog_only_reports_configured_names_and_the_correct_endpoint() {
        let mut c = Config::delivered();
        let body = br#"{"data":[{"id":"gpt-6.1-terra"},{"id":"gpt-live-1.2"},{"id":"private-remote-string"}]}"#;
        let text = report(&c, body).unwrap();
        assert!(text.contains(&c.provider.model) && !text.contains("private-remote-string"));
        c.provider.live = "gpt-live-1.2".into();
        c.live.key_env = Some("SAYHAND_SEPARATE_TEST_KEY".into());
        let text = report(&c, body).unwrap();
        assert!(text.contains("gpt-live-1.2") && text.contains(t("未查询", "unchecked")));
        assert!(report(&c, b"private-remote-string").is_err());
    }
}
