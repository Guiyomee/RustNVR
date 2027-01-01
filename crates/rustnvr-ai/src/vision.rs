//! A vision language model that looks at the best picture of an event
//! (`[ai.vision]`): one sentence describing it, and whether a real person is
//! there (a second opinion on the persons the object recognition found).
//!
//! Three kinds of services: Ollama (`/api/chat`), those with the chat
//! completions API of OpenAI (OpenAI, Mistral, OpenRouter, LM Studio, vLLM…)
//! and Claude, through the official Rust SDK of Anthropic. The model is
//! asked for a small JSON object; a reply that is not one still gives a
//! description (the whole text), without an opinion on persons.
//!
//! Nothing here blocks the recording: the caller waits for one answer at
//! most `timeout_seconds`, and goes on without it on any failure.

use crate::{AiError, MAX_REPLY, read_capped};
use base64::Engine as _;
use rustnvr_core::config::{VisionConfig, VisionProvider};
use rustnvr_core::secret::Secret;
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Longest description kept, in characters.
pub const MAX_DESCRIPTION: usize = 500;

/// What the model says of a picture.
#[derive(Clone, Debug, PartialEq)]
pub struct VisionAnswer {
    /// One sentence describing the picture, in the language asked.
    pub description: String,
    /// Whether at least one real person is in the picture; `None` when the
    /// reply did not say (then no second opinion).
    pub person: Option<bool>,
}

/// The vision language model of `[ai.vision]`, ready to be asked.
pub struct Vision {
    backend: Backend,
    provider: VisionProvider,
    model: String,
    timeout: Duration,
    task: String,
    max_per_hour: u32,
    /// Minutes Ollama keeps the model loaded after an answer (0: its own
    /// default, 5 minutes).
    keep_alive_minutes: u32,
    /// When the pictures of the last hour were sent (the hourly limit).
    sent: Mutex<VecDeque<Instant>>,
}

enum Backend {
    Ollama {
        client: reqwest::Client,
        url: String,
    },
    Openai {
        client: reqwest::Client,
        url: String,
        key: Option<Secret>,
    },
    Anthropic {
        client: anthropic::Client,
    },
}

/// What the description says when no prompt is set.
const DEFAULT_TASK: &str = "one short, factual sentence saying who or what is in the picture \
     and what they are doing.";

/// Most models listed for a service.
const MAX_MODELS: usize = 100;

/// Schema of the answer, for the services that can hold to one.
fn answer_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "description": { "type": "string" },
            "person": { "type": "boolean" }
        },
        "required": ["description", "person"],
        "additionalProperties": false
    })
}

impl Vision {
    /// The model of `config`; `env` reads the environment (`api_key_env`).
    pub fn from_config(
        config: &VisionConfig,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let problems = config.problems(&env);
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let key = config.resolve_api_key(&env)?;
        let timeout = config.timeout();
        let http = || {
            reqwest::Client::builder()
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(5)))
                // The address is set by an administrator: no redirection
                // to somewhere else.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| format!("HTTP client: {}", e.without_url()))
        };
        let backend = match config.provider {
            VisionProvider::Ollama => Backend::Ollama {
                client: http()?,
                url: config.base_url().unwrap_or_default(),
            },
            VisionProvider::Openai => Backend::Openai {
                client: http()?,
                url: config.base_url().unwrap_or_default(),
                key,
            },
            VisionProvider::Anthropic => {
                let key = key.ok_or("ai.vision: Claude needs an API key")?;
                let mut builder = anthropic::Client::builder()
                    .api_key(key.expose())
                    .timeout(timeout)
                    // As above: the picture goes nowhere else.
                    .max_redirects(0)
                    .max_retries(1);
                if let Some(url) = config
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                {
                    builder = builder.base_url(url.trim_end_matches('/'));
                }
                Backend::Anthropic {
                    client: builder.build().map_err(|e| format!("Claude client: {e}"))?,
                }
            }
        };
        let task = config
            .prompt
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(DEFAULT_TASK)
            .to_owned();
        Ok(Self {
            backend,
            provider: config.provider,
            model: config.model.trim().to_owned(),
            timeout,
            task,
            max_per_hour: config.max_per_hour,
            keep_alive_minutes: config.keep_alive_minutes,
            sent: Mutex::new(VecDeque::new()),
        })
    }

    /// Provider name (`ollama`, `openai`, `anthropic`).
    pub fn provider(&self) -> &'static str {
        self.provider.as_str()
    }

    /// Model name.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Takes one picture of the hourly allowance; false when it is spent.
    fn take_slot(&self) -> bool {
        let now = Instant::now();
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        while sent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(3600))
        {
            sent.pop_front();
        }
        if self.max_per_hour > 0 && sent.len() >= self.max_per_hour as usize {
            return false;
        }
        sent.push_back(now);
        true
    }

    /// What the model says of `jpeg`, the description written in the
    /// language `language` (ISO 639-1 code, `fr`). `Ok(None)`: the hourly
    /// limit is reached, nothing was sent.
    pub async fn look(&self, jpeg: &[u8], language: &str) -> Result<Option<VisionAnswer>, AiError> {
        if !self.take_slot() {
            return Ok(None);
        }
        let prompt = prompt(&self.task, language);
        let ask = async {
            match &self.backend {
                Backend::Ollama { client, url } => self.ollama(client, url, jpeg, &prompt).await,
                Backend::Openai { client, url, key } => {
                    self.openai(client, url, key.as_ref(), jpeg, &prompt).await
                }
                Backend::Anthropic { client } => self.anthropic(client, jpeg, &prompt).await,
            }
        };
        // The clients have their own delay; this one bounds the whole.
        let text = tokio::time::timeout(self.timeout + Duration::from_secs(1), ask)
            .await
            .map_err(|_| AiError::Timeout(self.timeout))??;
        parse_answer(&text).map(Some)
    }

    async fn ollama(
        &self,
        client: &reqwest::Client,
        url: &str,
        jpeg: &[u8],
        prompt: &str,
    ) -> Result<String, AiError> {
        let mut body = serde_json::json!({
            "model": self.model,
            "stream": false,
            "format": answer_schema(),
            "options": { "temperature": 0 },
            "messages": [{
                "role": "user",
                "content": prompt,
                "images": [base64::engine::general_purpose::STANDARD.encode(jpeg)],
            }],
        });
        // Loading the model takes tens of seconds: kept loaded between the
        // events of an evening, a picture is answered in a few seconds.
        if self.keep_alive_minutes > 0 {
            body["keep_alive"] = format!("{}m", self.keep_alive_minutes).into();
        }
        let reply: serde_json::Value =
            post_json(client, &format!("{url}/api/chat"), None, &body).await?;
        reply["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| AiError::Provider("reply without message.content".to_owned()))
    }

    async fn openai(
        &self,
        client: &reqwest::Client,
        url: &str,
        key: Option<&Secret>,
        jpeg: &[u8],
        prompt: &str,
    ) -> Result<String, AiError> {
        let image = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        );
        // No temperature nor token limit: some models refuse them, and the
        // answer is short anyway.
        let body = serde_json::json!({
            "model": self.model,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url", "image_url": { "url": image } },
                ],
            }],
        });
        let reply: serde_json::Value =
            post_json(client, &format!("{url}/chat/completions"), key, &body).await?;
        let content = &reply["choices"][0]["message"]["content"];
        // A string, or (some services) a list of parts.
        if let Some(text) = content.as_str() {
            return Ok(text.to_owned());
        }
        let parts: String = content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["text"].as_str())
            .collect();
        if parts.is_empty() {
            Err(AiError::Provider(
                "reply without choices[0].message.content".to_owned(),
            ))
        } else {
            Ok(parts)
        }
    }

    async fn anthropic(
        &self,
        client: &anthropic::Client,
        jpeg: &[u8],
        prompt: &str,
    ) -> Result<String, AiError> {
        use anthropic::types::beta::messages::{
            BetaBase64ImageSourceMediaType, BetaContentBlock, BetaContentBlockParam,
            BetaEffortLevel, BetaFallbacksParam, BetaImageBlockParam, BetaJsonOutputFormat,
            BetaMessageParam, BetaOutputConfig, BetaStopReason, MessageCreateParams,
        };
        let content: [BetaContentBlockParam; 2] = [
            BetaImageBlockParam::from_bytes(jpeg, BetaBase64ImageSourceMediaType::Jpeg).into(),
            BetaContentBlockParam::text(prompt),
        ];
        // Room for the thinking of the models that always think, and the
        // short answer.
        let mut params =
            MessageCreateParams::new(self.model.as_str(), [BetaMessageParam::user(content)], 4096);
        if claude_recent(&self.model) {
            params = params.output_config(
                BetaOutputConfig::new()
                    .format(BetaJsonOutputFormat::new(answer_schema()))
                    .effort(BetaEffortLevel::Low),
            );
        }
        if claude_has_fallback(&self.model) {
            // A refusal is answered by another model instead of nothing.
            params = params
                .add_beta("server-side-fallback-2026-07-01")
                .fallbacks(BetaFallbacksParam::Default);
        }
        let message = client
            .beta()
            .messages()
            .create(params)
            .await
            .map_err(|e| match e {
                anthropic::CallError::Timeout(_) => AiError::Timeout(self.timeout),
                anthropic::CallError::Api(e) => AiError::Provider(short(&e.to_string())),
                e => AiError::Unreachable(short(&e.to_string())),
            })?;
        if matches!(message.stop_reason, Some(BetaStopReason::Refusal)) {
            return Err(AiError::Provider("the model declined to answer".to_owned()));
        }
        // The text of the model that answered: what comes after the last
        // fallback block, if a first model refused.
        let mut text = String::new();
        for block in &message.content {
            match block {
                BetaContentBlock::Text(t) => text.push_str(&t.text),
                b if b.kind() == "fallback" => text.clear(),
                _ => {}
            }
        }
        Ok(text)
    }
}

impl Vision {
    /// The models the service offers, for the settings to choose from: the
    /// Ollama models that see pictures (all of them when Ollama does not
    /// say), the models of an OpenAI-compatible service, Claude's models.
    pub async fn models(&self) -> Result<Vec<String>, AiError> {
        let list = async {
            match &self.backend {
                Backend::Ollama { client, url } => ollama_models(client, url).await,
                Backend::Openai { client, url, key } => {
                    let reply = get_json(client, &format!("{url}/models"), key.as_ref()).await?;
                    Ok(reply["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|m| m["id"].as_str().map(str::to_owned))
                        .collect())
                }
                Backend::Anthropic { client } => {
                    let page = client
                        .models()
                        .list(anthropic::types::models::ModelListParams::new())
                        .await
                        .map_err(|e| match e {
                            anthropic::CallError::Timeout(_) => AiError::Timeout(self.timeout),
                            anthropic::CallError::Api(e) => {
                                AiError::Provider(short(&e.to_string()))
                            }
                            e => AiError::Unreachable(short(&e.to_string())),
                        })?;
                    Ok(page.iter().map(|m| m.id.clone()).collect())
                }
            }
        };
        let mut models: Vec<String> =
            tokio::time::timeout(self.timeout + Duration::from_secs(1), list)
                .await
                .map_err(|_| AiError::Timeout(self.timeout))??;
        models.retain(|m| !m.trim().is_empty() && m.len() <= 200);
        // Claude's list comes newest first; the others by name.
        if self.provider != VisionProvider::Anthropic {
            models.sort();
        }
        models.dedup();
        models.truncate(MAX_MODELS);
        Ok(models)
    }
}

/// The Ollama models that see pictures (`capabilities` of `/api/show`
/// holds `vision`); a model Ollama says nothing about is kept.
async fn ollama_models(client: &reqwest::Client, url: &str) -> Result<Vec<String>, AiError> {
    let tags = get_json(client, &format!("{url}/api/tags"), None).await?;
    let names: Vec<String> = tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            m["name"]
                .as_str()
                .or(m["model"].as_str())
                .map(str::to_owned)
        })
        .take(MAX_MODELS)
        .collect();
    let mut seeing = Vec::new();
    for name in names {
        let shown = post_json(
            client,
            &format!("{url}/api/show"),
            None,
            &serde_json::json!({ "model": name }),
        )
        .await;
        let sees = match shown
            .as_ref()
            .ok()
            .and_then(|s| s["capabilities"].as_array())
        {
            Some(caps) => caps.iter().any(|c| c.as_str() == Some("vision")),
            None => true,
        };
        if sees {
            seeing.push(name);
        }
    }
    Ok(seeing)
}

/// Models of Claude that take the answer schema and the effort.
fn claude_recent(model: &str) -> bool {
    [
        "claude-opus-5",
        "claude-sonnet-5",
        "claude-haiku-5",
        "claude-fable",
        "claude-mythos",
        "claude-opus-4-6",
        "claude-opus-4-7",
        "claude-opus-4-8",
        "claude-sonnet-4-6",
    ]
    .iter()
    .any(|p| model.starts_with(p))
}

/// Models of Claude whose refusals another model can answer on the server
/// (`fallbacks: "default"`).
fn claude_has_fallback(model: &str) -> bool {
    [
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-sonnet-5-5",
        "claude-fable-5-1",
        "claude-fable-5-2",
        "claude-mythos-5-1",
        "claude-mythos-5-2",
    ]
    .contains(&model)
}

/// The question sent with the picture.
fn prompt(task: &str, language: &str) -> String {
    format!(
        "This picture was taken by a security camera when it detected motion.\n\
         Answer with a JSON object only, without any other text: \
         {{\"description\": string, \"person\": boolean}}.\n\
         - \"description\": {task} Describe only what can be seen: never guess intentions \
         or feelings (hiding, prowling, suspicious…) and never invent what the picture does \
         not show. Write it in the language whose ISO 639-1 code is \"{language}\".\n\
         - \"person\": true if at least one real person is visible in the picture, false \
         otherwise (a poster, a statue, a mannequin, a reflection or a shadow is not a person)."
    )
}

/// An error text short enough for a log line.
fn short(text: &str) -> String {
    text.chars().take(300).collect()
}

/// Gets `url` and reads the JSON reply (1 MiB at most).
async fn get_json(
    client: &reqwest::Client,
    url: &str,
    key: Option<&Secret>,
) -> Result<serde_json::Value, AiError> {
    let mut request = client.get(url);
    if let Some(key) = key {
        request = request.bearer_auth(key.expose());
    }
    json_reply(request).await
}

/// Posts `body` and reads the JSON reply (1 MiB at most).
async fn post_json(
    client: &reqwest::Client,
    url: &str,
    key: Option<&Secret>,
    body: &serde_json::Value,
) -> Result<serde_json::Value, AiError> {
    let mut request = client.post(url).json(body);
    if let Some(key) = key {
        request = request.bearer_auth(key.expose());
    }
    json_reply(request).await
}

/// Sends `request` and reads the JSON reply (1 MiB at most).
async fn json_reply(request: reqwest::RequestBuilder) -> Result<serde_json::Value, AiError> {
    // Errors never carry the URL nor the key.
    let http = |e: reqwest::Error| AiError::Unreachable(e.without_url().to_string());
    let response = request.send().await.map_err(http)?;
    let status = response.status();
    let (bytes, cut) = read_capped(response, MAX_REPLY)
        .await
        .map_err(|e| AiError::Provider(format!("unreadable reply: {}", e.without_url())))?;
    if !status.is_success() {
        let detail = short(String::from_utf8_lossy(&bytes).trim());
        return Err(AiError::Provider(format!("HTTP {status}: {detail}")));
    }
    if cut {
        return Err(AiError::Provider("reply too large".to_owned()));
    }
    serde_json::from_slice(&bytes).map_err(|e| AiError::Provider(format!("unreadable reply: {e}")))
}

/// The answer in the text of the model: the JSON object it holds, or the
/// whole text as the description.
fn parse_answer(text: &str) -> Result<VisionAnswer, AiError> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        person: Option<bool>,
    }
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(a), Some(b)) if a < b => serde_json::from_str::<Raw>(&text[a..=b]).ok(),
        _ => None,
    };
    let (description, person) = match json {
        Some(raw) => (raw.description.unwrap_or_default(), raw.person),
        None => (text.to_owned(), None),
    };
    let description = clean(&description);
    if description.is_empty() && person.is_none() {
        return Err(AiError::Provider("empty answer".to_owned()));
    }
    Ok(VisionAnswer {
        description,
        person,
    })
}

/// One line of plain text, [`MAX_DESCRIPTION`] characters at most.
fn clean(text: &str) -> String {
    let one_line: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    one_line.chars().take(MAX_DESCRIPTION).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// Serves one HTTP request with `reply`; gives back the request.
    async fn one_shot(reply: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        one_shot_with("200 OK", reply).await
    }

    /// Same, with this status (and the header lines after it, if any).
    async fn one_shot_with(
        status: &str,
        reply: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let status = status.to_owned();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let task = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.expect("accept");
            let mut req = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = s.read(&mut buf).await.expect("read");
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            s.write_all(resp.as_bytes()).await.expect("write");
            String::from_utf8_lossy(&req).to_string()
        });
        (url, task)
    }

    fn config(provider: VisionProvider, url: &str) -> VisionConfig {
        VisionConfig {
            provider,
            url: Some(url.to_owned()),
            model: "test-model".into(),
            api_key: Some(Secret::new("k3y-for-tests")),
            api_key_env: None,
            timeout_seconds: 5,
            prompt: None,
            max_per_hour: 0,
            keep_alive_minutes: 30,
        }
    }

    #[test]
    fn answers_are_read_from_json_or_plain_text() {
        let a =
            parse_answer("Sure: {\"description\": \"A man\\n rings the bell.\", \"person\": true}")
                .expect("json");
        assert_eq!(a.description, "A man rings the bell.");
        assert_eq!(a.person, Some(true));
        let b = parse_answer("A cat crosses the lawn.").expect("text");
        assert_eq!(b.description, "A cat crosses the lawn.");
        assert_eq!(b.person, None);
        assert!(parse_answer("  ").is_err());
        let long = "x".repeat(2000);
        assert_eq!(
            parse_answer(&long).expect("long").description.len(),
            MAX_DESCRIPTION
        );
    }

    #[test]
    fn the_prompt_names_the_language_and_the_task() {
        let p = prompt(DEFAULT_TASK, "fr");
        assert!(p.contains("\"fr\""));
        assert!(p.contains(DEFAULT_TASK));
        // Even with a prompt of one's own: what is seen, no guessed intent.
        assert!(prompt("Say who is there.", "en").contains("never guess intentions"));
    }

    #[test]
    fn the_hourly_limit_holds() {
        let mut c = config(VisionProvider::Ollama, "http://127.0.0.1:9");
        c.max_per_hour = 2;
        let v = Vision::from_config(&c, |_| None).expect("vision");
        assert!(v.take_slot());
        assert!(v.take_slot());
        assert!(!v.take_slot());
    }

    #[test]
    fn claude_needs_a_key_and_settings_are_checked() {
        let mut c = config(VisionProvider::Anthropic, "");
        c.url = None;
        c.api_key = None;
        assert!(Vision::from_config(&c, |_| None).is_err());
        c.api_key_env = Some("VISION_KEY".into());
        assert!(Vision::from_config(&c, |_| Some("k".into())).is_ok());
        let mut bad = config(VisionProvider::Openai, "ftp://x");
        bad.model = " ".into();
        let problems = bad.problems(|_| None).join("; ");
        assert!(problems.contains("ai.vision.model"), "{problems}");
        assert!(problems.contains("ai.vision.url"), "{problems}");
    }

    #[test]
    fn recent_claude_models_are_recognized() {
        assert!(claude_recent("claude-opus-5-5"));
        assert!(claude_recent("claude-haiku-5-5"));
        assert!(!claude_recent("claude-haiku-4-5"));
        assert!(claude_has_fallback("claude-opus-5-5"));
        assert!(!claude_has_fallback("claude-haiku-5-5"));
    }

    #[tokio::test]
    async fn asks_ollama() {
        let (url, server) = one_shot(
            r#"{"model":"test-model","message":{"role":"assistant","content":"{\"description\":\"Une personne sonne.\",\"person\":true}"},"done":true}"#,
        )
        .await;
        let v =
            Vision::from_config(&config(VisionProvider::Ollama, &url), |_| None).expect("vision");
        let a = v
            .look(b"\xff\xd8jpeg", "fr")
            .await
            .expect("look")
            .expect("sent");
        assert_eq!(a.description, "Une personne sonne.");
        assert_eq!(a.person, Some(true));
        let req = server.await.expect("server");
        assert!(req.starts_with("POST /api/chat HTTP/1.1"), "{req}");
        assert!(req.contains("\"images\":[\"/9hqcGVn\"]"), "{req}");
        assert!(req.contains("\"format\":{"), "{req}");
        assert!(req.contains("\"keep_alive\":\"30m\""), "{req}");
        assert!(
            !req.to_ascii_lowercase().contains("authorization"),
            "no key for Ollama"
        );
    }

    #[tokio::test]
    async fn lists_the_models_of_an_openai_compatible_service() {
        let (url, server) = one_shot(
            r#"{"object":"list","data":[{"id":"pixtral-12b-latest"},{"id":"mistral-small-latest"},{"id":""}]}"#,
        )
        .await;
        let v = Vision::from_config(
            &config(VisionProvider::Openai, &format!("{url}/v1")),
            |_| None,
        )
        .expect("vision");
        let models = v.models().await.expect("models");
        assert_eq!(models, ["mistral-small-latest", "pixtral-12b-latest"]);
        let req = server.await.expect("server");
        assert!(req.starts_with("GET /v1/models HTTP/1.1"), "{req}");
        assert!(req.contains("authorization: Bearer k3y-for-tests"), "{req}");
    }

    #[tokio::test]
    async fn asks_an_openai_compatible_service() {
        let (url, server) = one_shot(
            r#"{"choices":[{"message":{"role":"assistant","content":"{\"description\":\"A van parks.\",\"person\":false}"}}]}"#,
        )
        .await;
        let v = Vision::from_config(
            &config(VisionProvider::Openai, &format!("{url}/v1/")),
            |_| None,
        )
        .expect("vision");
        let a = v
            .look(b"\xff\xd8jpeg", "en")
            .await
            .expect("look")
            .expect("sent");
        assert_eq!(a.description, "A van parks.");
        assert_eq!(a.person, Some(false));
        let req = server.await.expect("server");
        assert!(
            req.starts_with("POST /v1/chat/completions HTTP/1.1"),
            "{req}"
        );
        assert!(req.contains("authorization: Bearer k3y-for-tests"), "{req}");
        assert!(req.contains("data:image/jpeg;base64,/9hqcGVn"), "{req}");
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        // The server a redirect leads to: it must never be called.
        let other = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let target = other.local_addr().expect("addr");
        for provider in [
            VisionProvider::Ollama,
            VisionProvider::Openai,
            VisionProvider::Anthropic,
        ] {
            let status = format!("307 Temporary Redirect\r\nlocation: http://{target}/x");
            let (url, server) = one_shot_with(&status, "{}").await;
            let v = Vision::from_config(&config(provider, &url), |_| None).expect("vision");
            let err = v.look(b"\xff\xd8jpeg", "en").await.expect_err("redirect");
            server.await.expect("server");
            assert!(err.to_string().contains("307"), "{err}");
        }
        let called = tokio::time::timeout(Duration::from_millis(300), other.accept()).await;
        assert!(called.is_err(), "the other server was called");
    }

    #[tokio::test]
    async fn asks_claude() {
        let (url, server) = one_shot(
            r#"{"id":"msg_1","type":"message","role":"assistant","model":"claude-opus-5-5","content":[{"type":"text","text":"{\"description\":\"Nobody, only rain.\",\"person\":false}"}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"input_tokens":1000,"output_tokens":20}}"#,
        )
        .await;
        let mut c = config(VisionProvider::Anthropic, &url);
        c.model = "claude-opus-5-5".into();
        let v = Vision::from_config(&c, |_| None).expect("vision");
        let a = v
            .look(b"\xff\xd8jpeg", "en")
            .await
            .expect("look")
            .expect("sent");
        assert_eq!(a.description, "Nobody, only rain.");
        assert_eq!(a.person, Some(false));
        let req = server.await.expect("server");
        assert!(req.starts_with("POST /v1/messages"), "{req}");
        // The official SDK sends the key as a bearer token.
        assert!(req.contains("authorization: Bearer k3y-for-tests"), "{req}");
        assert!(
            req.contains("anthropic-beta: server-side-fallback-2026-07-01"),
            "{req}"
        );
        assert!(req.contains("\"fallbacks\":\"default\""), "{req}");
        assert!(req.contains("\"media_type\":\"image/jpeg\""), "{req}");
    }
}
