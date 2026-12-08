//! CLI'ın daemon'a erişimi (runtime.json'dan port + token).

use anyhow::{Result, anyhow, bail};
use qa_ipc::{RuntimeInfo, read_runtime};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::Duration;

pub struct Client {
    info: RuntimeInfo,
    agent: ureq::Agent,
}

impl Client {
    pub fn connect(home: &Path) -> Result<Self> {
        let info = read_runtime(home).map_err(|e| anyhow!("daemon is not running ({e}); start it with `qualityagent serve`"))?;
        let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(900))).build().into();
        Ok(Self { info, agent })
    }

    pub fn info(&self) -> &RuntimeInfo {
        &self.info
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1{path}", self.info.base_url())
    }

    fn finish<T: DeserializeOwned>(mut r: ureq::http::Response<ureq::Body>) -> Result<T> {
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string()?;
        if status >= 300 {
            let msg =
                serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or(text);
            bail!("HTTP {status}: {msg}");
        }
        Ok(serde_json::from_str(&text)?)
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Self::finish(self.agent.get(&self.url(path)).header("authorization", &format!("Bearer {}", self.info.token)).call()?)
    }

    pub fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        Self::finish(self.agent.post(&self.url(path)).header("authorization", &format!("Bearer {}", self.info.token)).send_json(body)?)
    }
}
