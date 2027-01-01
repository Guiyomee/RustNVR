//! Webhooks: an HTTP POST with the event as JSON (and its picture) to the
//! configured addresses, on motion, recognized objects and end of an event,
//! on crossings of lines, when a recording destination fails or recovers,
//! when a camera goes offline or comes back, when its picture freezes or is
//! covered, when the recording of a camera fails or works again, and when
//! object recognition fails several times in a row.
//! Discord webhooks, which refuse that JSON, get a Discord message instead
//! (an embed, the picture attached); ntfy topics a notification (the
//! picture attached), Telegram bots a message to their chat (a photo with
//! its caption). These three share one message (title, text, colour),
//! written as a Discord embed and rendered for each service when sent.
//!
//! These messages are in the language of RustNVR (`crate::texts::Words`,
//! keys `notifications.*`); RustNVR's JSON is the same in every language.
//!
//! Each webhook has its own bounded queue, served by its own task: a slow or
//! unreachable address delays neither the NVR nor the other webhooks.
//! Addresses may carry tokens: only their host is logged.

use super::Shared;
use crate::texts::Words;
use base64::Engine as _;
use bytes::Bytes;
use rustnvr_api::{ControlError, WebhookTestResult};
use rustnvr_core::config::{MANAGED_WEBHOOKS_FILE, WebhookConfig, WebhookEvent, WebhookKind};
use rustnvr_core::{
    CameraId, DetectionEvent, EventClipState, NvrEvent, PictureProblem, StreamRole, StreamState,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// Calls waiting to be sent to one webhook, at most (more are dropped, with
/// a warning).
const QUEUE: usize = 50;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// A video (up to 9 MB) takes longer to send than a message.
const CLIP_TIMEOUT: Duration = Duration::from_secs(60);
/// A failed call is tried once more after…
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// Events followed at the same time, at most (older ones forgotten).
const FOLLOWED: usize = 500;
/// The last ended events are remembered: they may still come again.
const LATE_EVENTS: i64 = 50;

/// Name of the picture attached to Discord, ntfy and Telegram messages.
const DISCORD_PICTURE: &str = "evenement.jpg";
/// Name of the video clip attached to them.
const CLIP_FILE: &str = "evenement.mp4";
/// Telegram's bot API.
const TELEGRAM_API: &str = "https://api.telegram.org";
/// Longest caption of a Telegram photo (characters).
const TELEGRAM_CAPTION: usize = 1024;
/// Characters of an error answer quoted in the error, at most.
const REASON_CHARS: usize = 160;

/// What is posted to a webhook.
enum Body {
    /// RustNVR's JSON (n8n, Node-RED, Home Assistant, scripts…).
    Json(Value),
    /// A message and its picture: a Discord message (`payload_json`, the
    /// picture attached), rendered for ntfy and Telegram when sent.
    Message {
        payload: Value,
        jpeg: Option<Bytes>,
        delivery: Delivery,
    },
    /// A short video of an event (`clip`), as a message with the MP4
    /// attached (Discord, ntfy, Telegram).
    Clip {
        payload: Value,
        mp4: Bytes,
        delivery: Delivery,
        /// Sent in its place when it cannot be (the webhook got no other
        /// message about the event: `clip_only`).
        alert: Option<Box<Body>>,
    },
}

impl Body {
    /// What a call carries, for the log: its kind and its title (the
    /// title of the message, or the `type` of RustNVR's JSON; never the
    /// address).
    fn summary(&self) -> (&'static str, String) {
        fn title(payload: &Value) -> String {
            let text = payload["embeds"][0]["title"]
                .as_str()
                .or_else(|| payload["content"].as_str())
                .unwrap_or_default();
            text.lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(80)
                .collect()
        }
        match self {
            Body::Json(v) => ("json", v["type"].as_str().unwrap_or_default().to_owned()),
            Body::Message { payload, jpeg, .. } => (
                if jpeg.is_some() {
                    "message with picture"
                } else {
                    "message"
                },
                title(payload),
            ),
            Body::Clip { payload, .. } => ("video", title(payload)),
        }
    }
}

/// How a message is delivered, as chosen for its kind of call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Delivery {
    /// ntfy priority (1 to 5); `None`: high for a failure, else ntfy's.
    priority: Option<u8>,
    /// Telegram: without a sound.
    silent: bool,
}

/// Values of the variables of a custom message (`{camera}`…).
type Vars = Vec<(&'static str, String)>;

/// Variables written with an accent, as French users type them.
const ACCENTED: [(&str, &str); 3] = [
    ("{durée}", "{duree}"),
    ("{échecs}", "{echecs}"),
    ("{caméra}", "{camera}"),
];

/// `template` with its variables replaced; unknown ones stay as written.
fn render(template: &str, vars: &[(&'static str, String)]) -> String {
    let mut out = template.to_owned();
    for (accented, plain) in ACCENTED {
        out = out.replace(accented, plain);
    }
    for (name, value) in vars {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// At most `max` characters of `text`.
fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The message for `hook` and a call of `kind`: `payload` (the default
/// message) with the title and text chosen for that kind, if any.
fn message(
    hook: &WebhookConfig,
    kind: WebhookEvent,
    payload: Value,
    jpeg: Option<Bytes>,
    vars: &[(&'static str, String)],
) -> Body {
    let (payload, delivery) = customized(hook, kind, payload, vars);
    Body::Message {
        payload,
        jpeg,
        delivery,
    }
}

/// `payload` with the title and text chosen for `kind`, if any, and how it
/// is delivered.
fn customized(
    hook: &WebhookConfig,
    kind: WebhookEvent,
    mut payload: Value,
    vars: &[(&'static str, String)],
) -> (Value, Delivery) {
    let chosen = hook.messages.get(&kind);
    if let Some(m) = chosen {
        let embed = &mut payload["embeds"][0];
        if let Some(title) = m.title.as_deref().filter(|t| !t.trim().is_empty()) {
            // Discord's limits.
            embed["title"] = cut(render(title.trim(), vars).trim(), 256).into();
        }
        if let Some(text) = m.text.as_deref().filter(|t| !t.trim().is_empty()) {
            embed["description"] = cut(render(text.trim(), vars).trim(), 4000).into();
        }
    }
    let delivery = Delivery {
        priority: chosen.and_then(|m| m.priority),
        silent: chosen.is_some_and(|m| m.silent),
    };
    (payload, delivery)
}

/// `{heure}` and `{date}` of `at_ms`, in the server's local time.
fn when_vars(w: &Words, at_ms: i64) -> Vars {
    let local = jiff::Timestamp::from_millisecond(at_ms)
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()));
    let format = |f: &str| {
        local
            .as_ref()
            .map(|t| t.strftime(f).to_string())
            .unwrap_or_default()
    };
    let date = w.fill(
        "notifications.date",
        &[
            ("day", &format("%d")),
            ("month", &format("%m")),
            ("year", &format("%Y")),
        ],
    );
    vec![("heure", format("%H:%M:%S")), ("date", date)]
}

/// An object for a message: `Voiture 92 %`, with its plate when read
/// (`Voiture 92 % (AB123CD)`); `Personne (caméra)` when the camera detected
/// it itself; `Voiture (garée)`, `Camion (garé)` for a parked vehicle.
fn object_text(w: &Words, o: &rustnvr_core::DetectedObject) -> String {
    let name = w.object(&o.label);
    if o.by_camera {
        return w.fill("notifications.byTheCamera", &[("object", &name)]);
    }
    if o.parked {
        let key = match o.label.as_str() {
            "car" | "motorcycle" => "notifications.parkedFeminine",
            _ => "notifications.parked",
        };
        return w.fill(key, &[("object", &name)]);
    }
    let plate = match (o.plate.as_deref(), o.plate_owner.as_deref()) {
        (Some(p), Some(owner)) => format!(" ({p}, {owner})"),
        (Some(p), None) => format!(" ({p})"),
        _ => String::new(),
    };
    let score = format!("{:.0}", f64::from(o.score) * 100.0);
    w.fill(
        "notifications.objectScore",
        &[("object", &name), ("score", &score)],
    ) + &plate
}

/// What started an event without object: the motion, the camera itself or
/// someone (a manual event).
fn trigger_text(w: &Words, event: &DetectionEvent) -> String {
    w.get(match event.kind {
        rustnvr_core::EventKind::Manual => "notifications.manualEvent",
        rustnvr_core::EventKind::Camera => "notifications.cameraDetection",
        _ => "notifications.motion",
    })
}

/// Variables of a call about an event.
fn event_vars(w: &Words, event: &DetectionEvent, camera_name: &str) -> Vars {
    let objet = match event.objects.first() {
        Some(o) => w.object(&o.label),
        None => trigger_text(w, event),
    };
    let objets = event
        .objects
        .iter()
        .map(|o| object_text(w, o))
        .collect::<Vec<_>>()
        .join(" · ");
    let plaque = event
        .objects
        .iter()
        .filter_map(|o| {
            o.plate.as_deref().map(|p| match o.plate_owner.as_deref() {
                Some(owner) => format!("{p} ({owner})"),
                None => p.to_owned(),
            })
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut vars = vec![
        ("camera", camera_name.to_owned()),
        ("objet", objet),
        ("objets", objets),
        ("plaque", plaque),
        ("zones", event.zones.join(", ")),
        ("description", event.description.clone().unwrap_or_default()),
        (
            "duree",
            event
                .end_ms
                .map(|end| duration_text(end - event.start_ms))
                .unwrap_or_default(),
        ),
    ];
    vars.extend(when_vars(w, event.end_ms.unwrap_or(event.start_ms)));
    vars
}

/// Whether `hook` gets messages (Discord, ntfy, Telegram) rather than
/// RustNVR's JSON.
fn gets_messages(hook: &WebhookConfig) -> bool {
    hook.kind() != WebhookKind::Json
}

/// Title, text and colour of a message (its Discord embed).
struct Note {
    title: String,
    text: String,
    color: u64,
}

fn note(payload: &Value) -> Note {
    let embed = &payload["embeds"][0];
    Note {
        title: embed["title"].as_str().unwrap_or("RustNVR").to_owned(),
        text: embed["description"].as_str().unwrap_or_default().to_owned(),
        color: embed["color"].as_u64().unwrap_or(0),
    }
}

/// Emoji tags of a ntfy notification, after the colour of the message:
/// red (a failure), green (back to normal).
fn ntfy_tags(color: u64) -> Option<&'static str> {
    match color {
        0xEF_44_44 => Some("rotating_light"),
        0x22_C5_5E => Some("white_check_mark"),
        _ => None,
    }
}

/// The ntfy notification of a message: title and tags in the query (it
/// takes UTF-8, headers do not); the text as the body, or, with a picture,
/// the picture as the body (an attachment) and the text in the query.
fn ntfy_request(
    client: &reqwest::Client,
    hook: &WebhookConfig,
    payload: &Value,
    attachment: Option<(&Bytes, &'static str)>,
    delivery: Delivery,
) -> Result<reqwest::RequestBuilder, Failure> {
    let note = note(payload);
    let mut url = reqwest::Url::parse(hook.url.trim()).map_err(|_| Failure {
        status: None,
        message: "adresse du sujet ntfy invalide".to_owned(),
    })?;
    let text = if note.text.is_empty() {
        note.title.clone()
    } else {
        note.text.clone()
    };
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("title", &note.title);
        let tags = ntfy_tags(note.color);
        if let Some(tags) = tags {
            query.append_pair("tags", tags);
        }
        match delivery.priority {
            Some(p) => {
                query.append_pair("priority", &p.to_string());
            }
            None if tags == Some("rotating_light") => {
                query.append_pair("priority", "high");
            }
            None => {}
        }
        if let Some((_, name)) = attachment {
            query.append_pair("message", &text);
            query.append_pair("filename", name);
        }
    }
    let mut request = client.post(url);
    if let Some(token) = hook
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        request = request.bearer_auth(token);
    }
    Ok(match attachment {
        Some((bytes, _)) => request.body(bytes.clone()),
        None => request.body(text),
    })
}

/// `<`, `>` and `&` written for Telegram's HTML.
fn telegram_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The Telegram message of a message: the title in bold, then the text; a
/// photo with this caption when there is a picture.
fn telegram_request(
    client: &reqwest::Client,
    hook: &WebhookConfig,
    payload: &Value,
    jpeg: Option<&Bytes>,
    delivery: Delivery,
) -> Result<reqwest::RequestBuilder, Failure> {
    let note = note(payload);
    let token = hook.token.as_deref().unwrap_or_default().trim();
    let chat = hook
        .chat_id
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_owned();
    // Cut before escaping, never in the middle of `&amp;`.
    let room = TELEGRAM_CAPTION.saturating_sub(note.title.chars().count() + 2);
    let body: String = note.text.chars().take(room).collect();
    let mut text = format!("<b>{}</b>", telegram_escape(&note.title));
    if !body.is_empty() {
        text.push('\n');
        text.push_str(&telegram_escape(&body));
    }
    let failed = || Failure {
        status: None,
        message: "échec de l'envoi".to_owned(),
    };
    Ok(match jpeg {
        Some(jpeg) => {
            let picture = reqwest::multipart::Part::bytes(jpeg.to_vec())
                .file_name(DISCORD_PICTURE)
                .mime_str("image/jpeg")
                .map_err(|_| failed())?;
            let form = reqwest::multipart::Form::new()
                .text("chat_id", chat)
                .text("caption", text)
                .text("parse_mode", "HTML")
                .text("disable_notification", delivery.silent.to_string())
                .part("photo", picture);
            client
                .post(format!("{TELEGRAM_API}/bot{token}/sendPhoto"))
                .multipart(form)
        }
        None => client
            .post(format!("{TELEGRAM_API}/bot{token}/sendMessage"))
            .json(&json!({
                "chat_id": chat,
                "text": text,
                "parse_mode": "HTML",
                "disable_notification": delivery.silent,
            })),
    })
}

/// The Telegram message of a clip: a video with the message as its caption.
fn telegram_video_request(
    client: &reqwest::Client,
    hook: &WebhookConfig,
    payload: &Value,
    mp4: &Bytes,
    delivery: Delivery,
) -> Result<reqwest::RequestBuilder, Failure> {
    let note = note(payload);
    let token = hook.token.as_deref().unwrap_or_default().trim();
    let chat = hook
        .chat_id
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let room = TELEGRAM_CAPTION.saturating_sub(note.title.chars().count() + 2);
    let body: String = note.text.chars().take(room).collect();
    let mut text = format!("<b>{}</b>", telegram_escape(&note.title));
    if !body.is_empty() {
        text.push('\n');
        text.push_str(&telegram_escape(&body));
    }
    let video = reqwest::multipart::Part::bytes(mp4.to_vec())
        .file_name(CLIP_FILE)
        .mime_str("video/mp4")
        .map_err(|_| Failure {
            status: None,
            message: "échec de l'envoi".to_owned(),
        })?;
    let form = reqwest::multipart::Form::new()
        .text("chat_id", chat)
        .text("caption", text)
        .text("parse_mode", "HTML")
        .text("supports_streaming", "true")
        .text("disable_notification", delivery.silent.to_string())
        .part("video", video);
    Ok(client
        .post(format!("{TELEGRAM_API}/bot{token}/sendVideo"))
        .multipart(form))
}

/// One call to make.
struct Call {
    hook: WebhookConfig,
    body: Body,
}

/// Why a call failed.
#[derive(Debug)]
struct Failure {
    /// HTTP status, if the address answered.
    status: Option<u16>,
    /// In French, for the interface and the log; never the address.
    message: String,
}

/// The client of the webhooks. It follows no redirect: the event, and the
/// address of the webhook (a token, often) as the referer, would go to a
/// server nobody configured. No default client instead when it cannot be
/// built: that one follows them.
fn client() -> Result<reqwest::Client, Failure> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(format!("RustNVR/{}", rustnvr_core::release_version()))
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .build()
        .map_err(|_| Failure {
            status: None,
            message: "client HTTP indisponible".to_owned(),
        })
}

/// What to say of a redirect: its status, the scheme and host it leads to
/// when they are not those of the webhook (never the rest of the address,
/// which may hold a token), and what to do.
fn redirect_message(response: &reqwest::Response) -> String {
    let target = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|l| l.to_str().ok())
        .and_then(|l| response.url().join(l).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| u.origin())
        .filter(|o| *o != response.url().origin())
        .map(|o| o.ascii_serialization())
        .filter(|o| o.len() <= REASON_CHARS)
        .map_or_else(String::new, |o| format!(" ({o})"));
    format!(
        "réponse {} : ce webhook redirige vers une autre adresse{target}, que RustNVR ne suit pas ; indiquez l'adresse finale du webhook (souvent https:// au lieu de http://)",
        response.status().as_u16()
    )
}

/// Posts `body` to `hook`; the HTTP status, or why it failed.
async fn post(client: &reqwest::Client, hook: &WebhookConfig, body: &Body) -> Result<u16, Failure> {
    let request = match (hook.kind(), body) {
        (_, Body::Json(value)) => client.post(&hook.url).json(value),
        (
            WebhookKind::Ntfy,
            Body::Message {
                payload,
                jpeg,
                delivery,
            },
        ) => ntfy_request(
            client,
            hook,
            payload,
            jpeg.as_ref().map(|j| (j, DISCORD_PICTURE)),
            *delivery,
        )?,
        (
            WebhookKind::Ntfy,
            Body::Clip {
                payload,
                mp4,
                delivery,
                ..
            },
        ) => ntfy_request(client, hook, payload, Some((mp4, CLIP_FILE)), *delivery)?,
        (
            WebhookKind::Telegram,
            Body::Clip {
                payload,
                mp4,
                delivery,
                ..
            },
        ) => telegram_video_request(client, hook, payload, mp4, *delivery)?,
        (_, Body::Clip { payload, mp4, .. }) => {
            let video = reqwest::multipart::Part::bytes(mp4.to_vec())
                .file_name(CLIP_FILE)
                .mime_str("video/mp4")
                .map_err(|_| Failure {
                    status: None,
                    message: "échec de l'envoi".to_owned(),
                })?;
            let form = reqwest::multipart::Form::new()
                .text("payload_json", payload.to_string())
                .part("files[0]", video);
            client.post(&hook.url).multipart(form)
        }
        (
            WebhookKind::Telegram,
            Body::Message {
                payload,
                jpeg,
                delivery,
            },
        ) => telegram_request(client, hook, payload, jpeg.as_ref(), *delivery)?,
        (
            _,
            Body::Message {
                payload,
                jpeg: None,
                ..
            },
        ) => client.post(&hook.url).json(payload),
        (
            _,
            Body::Message {
                payload,
                jpeg: Some(jpeg),
                ..
            },
        ) => {
            let request = client.post(&hook.url);
            let picture = reqwest::multipart::Part::bytes(jpeg.to_vec())
                .file_name(DISCORD_PICTURE)
                .mime_str("image/jpeg")
                .map_err(|_| Failure {
                    status: None,
                    message: "échec de l'envoi".to_owned(),
                })?;
            let form = reqwest::multipart::Form::new()
                .text("payload_json", payload.to_string())
                .part("files[0]", picture);
            request.multipart(form)
        }
    };
    let request = match body {
        Body::Clip { .. } => request.timeout(CLIP_TIMEOUT),
        _ => request,
    };
    let response = request.send().await.map_err(|e| Failure {
        status: None,
        // reqwest errors may quote the address: keep only what failed.
        message: if e.is_timeout() {
            "pas de réponse (délai dépassé)".to_owned()
        } else if e.is_connect() {
            "connexion impossible".to_owned()
        } else {
            "échec de l'envoi".to_owned()
        },
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(status.as_u16());
    }
    if status.is_redirection() {
        return Err(Failure {
            status: Some(status.as_u16()),
            message: redirect_message(&response),
        });
    }
    // An error page is only read for its reason: its first 4 KiB will do.
    let text = read_capped(response, 4096)
        .await
        .map(|(body, _)| String::from_utf8_lossy(&body).into_owned())
        .unwrap_or_default();
    Err(Failure {
        status: Some(status.as_u16()),
        message: match reason(&text, &hook.url) {
            Some(why) => format!("réponse {} : {why}", status.as_u16()),
            None => format!("réponse {}", status.as_u16()),
        },
    })
}

/// Short reason quoted from an error answer: the `message` of a JSON answer
/// (Discord, most APIs; `description` for Telegram, `error` for ntfy), else
/// the start of a plain text answer; nothing for an empty answer or an
/// HTML page. What it repeats of `url`, the address called, is hidden.
fn reason(text: &str, url: &str) -> Option<String> {
    let text = text.trim();
    let message = match serde_json::from_str::<Value>(text) {
        Ok(v) => ["message", "description", "error"]
            .iter()
            .find_map(|k| v.get(*k).and_then(Value::as_str))?
            .to_owned(),
        Err(_) if text.is_empty() || text.starts_with('<') => return None,
        Err(_) => text.to_owned(),
    };
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    // Before it is cut: the start of a secret would not be recognized.
    let line = hide_address(&line, url);
    if line.is_empty() {
        return None;
    }
    let mut short: String = line.chars().take(REASON_CHARS).collect();
    if short.len() < line.len() {
        short.push('…');
    }
    Some(short)
}

/// `text` without the parts of the address `url` it repeats, its host aside:
/// servers quote the path called in their errors (« webhook "abc" is not
/// registered »), and that path often is the secret. Short parts and the
/// usual words of these addresses are left, to keep the reason readable.
fn hide_address(text: &str, url: &str) -> String {
    const USUAL: [&str; 3] = ["webhook", "webhooks", "services"];
    let rest = url.trim().split_once("://").map_or("", |(_, r)| r);
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let account = authority.rsplit_once('@').map_or("", |(a, _)| a);
    let mut parts: Vec<&str> = path
        .split(['/', '?', '&', '=', '#'])
        .chain(account.split(':'))
        .filter(|p| p.len() >= 6 && !USUAL.contains(p))
        .collect();
    // The longest first: a part may start with another one.
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    parts
        .iter()
        .fold(text.to_owned(), |t, part| t.replace(part, "•••"))
}

/// Sends the queued calls, one at a time.
async fn send_calls(mut rx: mpsc::Receiver<Call>, cancel: CancellationToken) {
    let client = match client() {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e.message, "webhook calls cannot be sent");
            return;
        }
    };
    loop {
        let call = tokio::select! {
            _ = cancel.cancelled() => return,
            call = rx.recv() => match call { Some(c) => c, None => return },
        };
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = deliver(&client, &call, RETRY_AFTER) => {}
        }
    }
}

/// Makes a call; a video that cannot be sent gives way to its alert.
async fn deliver(client: &reqwest::Client, call: &Call, retry_after: Duration) {
    if deliver_body(client, &call.hook, &call.body, retry_after).await {
        return;
    }
    if let Body::Clip {
        alert: Some(alert), ..
    } = &call.body
    {
        deliver_body(client, &call.hook, alert, retry_after).await;
    }
}

/// Posts `body`, once more after a failure; whether it was accepted.
async fn deliver_body(
    client: &reqwest::Client,
    hook: &WebhookConfig,
    body: &Body,
    retry_after: Duration,
) -> bool {
    let mut result = post(client, hook, body).await;
    if result.is_err() {
        tokio::time::sleep(retry_after).await;
        result = post(client, hook, body).await;
    }
    // Every call is logged, sent or not: whether a notification went out
    // can be read in the log afterwards.
    let (what, title) = body.summary();
    match result {
        Ok(status) => {
            info!(webhook = %hook.name, host = hook.host(), status, what, title, "webhook sent");
            true
        }
        Err(e) => {
            warn!(webhook = %hook.name, host = hook.host(), what, title, error = %e.message, "webhook call failed");
            false
        }
    }
}

/// What was already sent for an event.
#[derive(Default)]
struct Sent {
    motion: bool,
    /// Kinds of objects (labels) already announced: a new one (the person
    /// found after the dog in a long event) makes another « objects » call.
    objects: Vec<String>,
    /// Its end was announced. An event may come again after its end, when
    /// its picture or its objects are late.
    ended: bool,
    /// Webhooks (their queue key) its video is being made for.
    clips: Vec<String>,
}

/// Forgets events once more than [`FOLLOWED`] are kept: the ended ones,
/// but for the latest (`now_id`: the event that comes).
fn forget_old(sent: &mut HashMap<i64, Sent>, now_id: i64) {
    if sent.len() <= FOLLOWED {
        return;
    }
    sent.retain(|id, s| !s.ended || *id > now_id.saturating_sub(LATE_EVENTS));
    if sent.len() > FOLLOWED {
        sent.clear();
    }
}

/// The kinds of `objects` not in `announced` yet (added there).
fn new_kinds(announced: &mut Vec<String>, objects: &[rustnvr_core::DetectedObject]) -> Vec<String> {
    let mut new = Vec::new();
    // A parked vehicle is not news.
    for o in objects.iter().filter(|o| o.counts()) {
        if !announced.contains(&o.label) {
            announced.push(o.label.clone());
            new.push(o.label.clone());
        }
    }
    new
}

/// Whether `hook` gets the « objects » call that announces the kinds
/// `fresh`: with an object filter, only when one of them is in it (a hook
/// for people is not called again because a dog joined).
fn wants_kinds(hook: &WebhookConfig, fresh: &[String]) -> bool {
    hook.objects.is_empty() || fresh.iter().any(|l| hook.objects.contains(l))
}

/// Whether the schedule of `hook` covers `at_ms` (local time of the
/// server): always without ranges.
fn in_schedule(hook: &WebhookConfig, at_ms: i64) -> bool {
    if hook.schedule.is_empty() {
        return true;
    }
    let (day, minute) = super::detection::week_minute_at(at_ms);
    rustnvr_core::schedule::active(&hook.schedule, day, minute)
}

/// Whether `hook` wants the `kind` call for `event` (the whole event follows
/// the schedule at its start).
fn wanted(hook: &WebhookConfig, kind: WebhookEvent, event: &DetectionEvent) -> bool {
    if !hook.enabled || !hook.events.contains(&kind) || !in_schedule(hook, event.start_ms) {
        return false;
    }
    if !hook.cameras.is_empty() && !hook.cameras.iter().any(|c| c == event.camera.as_str()) {
        return false;
    }
    if hook.objects.is_empty() {
        return true;
    }
    // With an object filter: only calls about one of these objects (a
    // parked vehicle is not one).
    kind != WebhookEvent::Motion
        && event
            .objects
            .iter()
            .any(|o| o.counts() && hook.objects.contains(&o.label))
}

/// JSON sent when a time-lapse video is ready.
fn timelapse_body(t: &rustnvr_core::TimelapseReady, camera_name: &str) -> Value {
    json!({
        "type": "timelapse",
        "camera": t.camera.as_str(),
        "camera_name": camera_name,
        "rule": t.rule,
        "rule_name": t.rule_name,
        "video": t.video,
        "path": t.path,
        "url": t.url,
        "bytes": t.bytes,
    })
}

fn kind_name(kind: WebhookEvent) -> &'static str {
    match kind {
        WebhookEvent::Motion => "motion",
        WebhookEvent::Objects => "objects",
        WebhookEvent::End => "end",
        WebhookEvent::Crossing => "crossing",
        WebhookEvent::Storage => "storage",
        WebhookEvent::Backup => "backup",
        WebhookEvent::Camera => "camera",
        WebhookEvent::Recording => "recording",
        WebhookEvent::Ai => "ai",
        WebhookEvent::Clip => "clip",
        WebhookEvent::Timelapse => "timelapse",
        WebhookEvent::Description => "description",
        WebhookEvent::Face => "face",
    }
}

/// JSON sent for `event`.
fn body(kind: &str, event: &DetectionEvent, camera_name: &str, image: Option<&[u8]>) -> Value {
    let mut v = json!({
        "type": kind,
        "camera": event.camera.as_str(),
        "camera_name": camera_name,
        "event": {
            "id": event.id,
            "kind": event.kind.as_str(),
            "start_ms": event.start_ms,
            "end_ms": event.end_ms,
            "score": (f64::from(event.score) * 1000.0).round() / 1000.0,
            "zones": event.zones,
            "objects": event.objects,
        },
        "image": image.map(|jpeg| format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        )),
        "rustnvr": rustnvr_core::release_version(),
    });
    // The sentence of the vision model, when it is already there.
    if let Some(d) = &event.description {
        v["event"]["description"] = d.as_str().into();
    }
    v
}

/// JSON sent when the clip of `event` is ready: the event, then the clip.
fn clip_body(event: &DetectionEvent, camera_name: &str, url: &str, bytes: u64) -> Value {
    let mut v = body("clip", event, camera_name, None);
    if let Some(o) = v.as_object_mut() {
        o.remove("image");
        o.insert("clip_url".into(), url.into());
        o.insert("clip_bytes".into(), bytes.into());
    }
    v
}

/// « 45 s », « 2 min 05 s », « 1 h 02 min ».
fn duration_text(ms: i64) -> String {
    let s = (ms.max(0) + 500) / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// Discord message (`payload_json`) for `event`; the embed shows the
/// attached picture when `with_picture`.
fn discord_payload(
    w: &Words,
    kind: &str,
    event: &DetectionEvent,
    camera_name: &str,
    with_picture: bool,
) -> Value {
    let objects = event
        .objects
        .iter()
        .map(|o| object_text(w, o))
        .collect::<Vec<_>>()
        .join(" · ");
    let (title, color, at_ms) = match kind {
        "motion" => (
            format!("{} · {camera_name}", trigger_text(w, event)),
            0xF5_9E_0B,
            event.start_ms,
        ),
        "objects" => {
            let first = event
                .objects
                .iter()
                .find(|o| o.counts())
                .or(event.objects.first())
                .map_or_else(|| w.get("notifications.object"), |o| w.object(&o.label));
            (
                format!("{first} · {camera_name}"),
                0x3B_82_F6,
                event.start_ms,
            )
        }
        "end" => (
            w.fill("notifications.endTitle", &[("camera", camera_name)]),
            0x6B_72_80,
            event.end_ms.unwrap_or(event.start_ms),
        ),
        "description" => (
            w.fill("notifications.descriptionTitle", &[("camera", camera_name)]),
            0x8B_5C_F6,
            event.start_ms,
        ),
        _ => (w.get("notifications.testTitle"), 0x22_C5_5E, event.start_ms),
    };
    let mut lines = Vec::new();
    if kind == "test" {
        lines.push(w.get("notifications.testText"));
    }
    if let Some(d) = &event.description {
        lines.push(format!("*{d}*"));
    }
    if !objects.is_empty() {
        lines.push(objects);
    }
    if !event.zones.is_empty() {
        lines.push(w.fill("notifications.zones", &[("zones", &event.zones.join(", "))]));
    }
    if let (Some(end), "end") = (event.end_ms, kind) {
        lines.push(w.fill(
            "notifications.duration",
            &[("duration", &duration_text(end - event.start_ms))],
        ));
    }
    let footer = if kind == "test" {
        format!("RustNVR {}", rustnvr_core::release_version())
    } else {
        format!(
            "RustNVR {} · {}",
            rustnvr_core::release_version(),
            w.fill("notifications.event", &[("id", &event.id.to_string())])
        )
    };
    let mut embed = json!({
        "title": title,
        "color": color,
        "footer": { "text": footer },
    });
    if !lines.is_empty() {
        embed["description"] = lines.join("\n").into();
    }
    if let Ok(at) = jiff::Timestamp::from_millisecond(at_ms) {
        embed["timestamp"] = at.to_string().into();
    }
    let mut payload = json!({ "embeds": [embed] });
    if with_picture {
        payload["embeds"][0]["image"] = json!({ "url": format!("attachment://{DISCORD_PICTURE}") });
        payload["attachments"] = json!([{ "id": 0, "filename": DISCORD_PICTURE }]);
    }
    payload
}

/// What to post to `hook` for `event`: a message for Discord, ntfy and
/// Telegram, RustNVR's JSON otherwise.
fn request(
    w: &Words,
    hook: &WebhookConfig,
    kind: &str,
    event: &DetectionEvent,
    camera_name: &str,
    jpeg: Option<&Bytes>,
) -> Body {
    if gets_messages(hook) {
        // The test call shows the message chosen for motion.
        let call = match kind {
            "objects" => WebhookEvent::Objects,
            "end" => WebhookEvent::End,
            "description" => WebhookEvent::Description,
            _ => WebhookEvent::Motion,
        };
        message(
            hook,
            call,
            discord_payload(w, kind, event, camera_name, jpeg.is_some()),
            jpeg.cloned(),
            &event_vars(w, event, camera_name),
        )
    } else {
        Body::Json(body(kind, event, camera_name, jpeg.map(|b| &b[..])))
    }
}

/// Picture of the event (with the boxes of the objects for `objects`).
async fn picture(shared: &Shared, kind: WebhookEvent, event: &DetectionEvent) -> Option<Vec<u8>> {
    let db = shared.database.as_ref()?;
    let path = db.thumbnail_path(event.id).await.ok().flatten()?;
    let jpeg = tokio::fs::read(path).await.ok()?;
    if kind != WebhookEvent::Objects {
        return Some(jpeg);
    }
    let boxes: Vec<[f32; 4]> = event.objects.iter().filter_map(|o| o.bbox).collect();
    match rustnvr_motion::boxed_jpeg(&shared.ffmpeg, jpeg.clone().into(), &boxes).await {
        Ok(boxed) => Some(boxed.to_vec()),
        Err(_) => Some(jpeg),
    }
}

/// Whether a webhook wants a crossing of `camera`, seen with `object`.
fn wants_crossing(hook: &WebhookConfig, camera: &str, object: Option<&str>) -> bool {
    hook.enabled
        && hook.events.contains(&WebhookEvent::Crossing)
        && (hook.cameras.is_empty() || hook.cameras.iter().any(|c| c == camera))
        && (hook.objects.is_empty() || object.is_some_and(|o| hook.objects.iter().any(|h| h == o)))
}

/// Whether some webhook wants the picture of the crossings of `camera`
/// (taken only then).
pub(super) fn want_crossing_picture(shared: &Shared, camera: &rustnvr_core::CameraId) -> bool {
    shared
        .webhooks
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        // A webhook limited to objects gets only checked crossings, whose
        // picture is always taken.
        .any(|h| h.image && h.objects.is_empty() && wants_crossing(h, camera.as_str(), None))
}

/// A crossing of a line, for the calls.
struct CrossingCall<'a> {
    camera: &'a str,
    camera_name: &'a str,
    line: &'a str,
    forward: bool,
    at_ms: i64,
    today: u64,
    object: Option<&'a str>,
}

/// « dans le sens de la flèche » or « dans l'autre sens ».
fn direction_text(w: &Words, forward: bool) -> String {
    w.get(if forward {
        "notifications.withTheArrow"
    } else {
        "notifications.againstTheArrow"
    })
}

/// JSON sent for a crossing.
fn crossing_body(c: &CrossingCall<'_>, image: Option<&[u8]>) -> Value {
    json!({
        "type": "crossing",
        "camera": c.camera,
        "camera_name": c.camera_name,
        "crossing": {
            "line": c.line,
            "direction": if c.forward { "forward" } else { "backward" },
            "at_ms": c.at_ms,
            "today": c.today,
            "object": c.object,
        },
        "image": image.map(|jpeg| format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        )),
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// A recognized face at the end of an event (live face recognition).
#[derive(Clone, Copy)]
struct FaceCall<'a> {
    camera: &'a str,
    camera_name: &'a str,
    /// The recognized person's name, or `None` for an unknown face.
    person: Option<&'a str>,
    event_id: i64,
    score: f32,
    at_ms: i64,
}

/// JSON sent for a recognized face (`type: "face"`).
fn face_body(c: &FaceCall<'_>) -> Value {
    json!({
        "type": "face",
        "camera": c.camera,
        "camera_name": c.camera_name,
        "face": {
            "person": c.person,
            "unknown": c.person.is_none(),
            "event_id": c.event_id,
            "score": (f64::from(c.score) * 1000.0).round() / 1000.0,
            "at_ms": c.at_ms,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables offered to a customized face message.
fn face_vars(w: &Words, c: &FaceCall<'_>) -> Vars {
    let mut vars = vec![
        ("camera", c.camera_name.to_owned()),
        (
            "personne",
            c.person
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| w.get("notifications.faceUnknownWho")),
        ),
        ("score", format!("{:.0}", f64::from(c.score) * 100.0)),
    ];
    vars.extend(when_vars(w, c.at_ms));
    vars
}

/// Default Discord message for a recognized face.
fn face_discord(w: &Words, c: &FaceCall<'_>) -> Value {
    let (title, text, colour) = match c.person {
        Some(name) => (
            w.fill(
                "notifications.faceKnownTitle",
                &[("name", name), ("camera", c.camera_name)],
            ),
            w.fill("notifications.faceKnownText", &[("name", name)]),
            0x22_C5_5E,
        ),
        None => (
            w.fill(
                "notifications.faceUnknownTitle",
                &[("camera", c.camera_name)],
            ),
            w.get("notifications.faceUnknownText"),
            0xF5_9E_0B,
        ),
    };
    discord_message(title, colour, text, c.at_ms, false)
}

/// Discord message with one embed (the attached picture shown when
/// `with_picture`).
fn discord_message(
    title: String,
    color: u32,
    description: String,
    at_ms: i64,
    with_picture: bool,
) -> Value {
    let mut embed = json!({
        "title": title,
        "color": color,
        "description": description,
        "footer": { "text": format!("RustNVR {}", rustnvr_core::release_version()) },
    });
    if let Ok(at) = jiff::Timestamp::from_millisecond(at_ms) {
        embed["timestamp"] = at.to_string().into();
    }
    let mut payload = json!({ "embeds": [embed] });
    if with_picture {
        payload["embeds"][0]["image"] = json!({ "url": format!("attachment://{DISCORD_PICTURE}") });
        payload["attachments"] = json!([{ "id": 0, "filename": DISCORD_PICTURE }]);
    }
    payload
}

/// What crossed a line: the object seen there, if any.
fn crosser_text(w: &Words, c: &CrossingCall<'_>) -> String {
    c.object
        .map_or_else(|| w.get("notifications.crossing"), |o| w.object(o))
}

/// Variables of a crossing.
fn crossing_vars(w: &Words, c: &CrossingCall<'_>) -> Vars {
    let mut vars = vec![
        ("camera", c.camera_name.to_owned()),
        ("ligne", c.line.to_owned()),
        ("sens", direction_text(w, c.forward)),
        ("compte", c.today.to_string()),
        ("objet", crosser_text(w, c)),
    ];
    vars.extend(when_vars(w, c.at_ms));
    vars
}

/// Discord message for a crossing.
fn crossing_discord(w: &Words, c: &CrossingCall<'_>, with_picture: bool) -> Value {
    let crossed = w.fill(
        "notifications.crossed",
        &[
            ("line", c.line),
            ("direction", &direction_text(w, c.forward)),
        ],
    );
    let today = if c.today > 1 {
        "notifications.crossingsToday"
    } else {
        "notifications.crossingToday"
    };
    let today = w.fill(today, &[("count", &c.today.to_string())]);
    discord_message(
        format!("{} · {} · {}", crosser_text(w, c), c.line, c.camera_name),
        0x8B_5C_F6,
        format!("{crossed}\n{today}"),
        c.at_ms,
        with_picture,
    )
}

/// JSON sent when a destination changes state.
fn storage_body(destination: &str, name: &str, problem: Option<&str>, at_ms: i64) -> Value {
    json!({
        "type": "storage",
        "storage": {
            "destination": destination,
            "name": name,
            "available": problem.is_none(),
            "problem": problem,
            "at_ms": at_ms,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of a change of a destination.
fn storage_vars(w: &Words, name: &str, problem: Option<&str>, at_ms: i64) -> Vars {
    let etat = if problem.is_some() {
        "notifications.storageDegraded"
    } else {
        "notifications.storageBack"
    };
    let mut vars = vec![
        ("stockage", name.to_owned()),
        ("etat", w.get(etat)),
        ("erreur", problem.map(|p| w.problem(p)).unwrap_or_default()),
    ];
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message when a destination changes state.
fn storage_discord(w: &Words, name: &str, problem: Option<&str>, at_ms: i64) -> Value {
    match problem {
        Some(problem) => discord_message(
            w.fill("notifications.storageDegradedTitle", &[("storage", name)]),
            0xEF_44_44,
            w.problem(problem),
            at_ms,
            false,
        ),
        None => discord_message(
            w.fill("notifications.storageBackTitle", &[("storage", name)]),
            0x22_C5_5E,
            w.get("notifications.storageBackText"),
            at_ms,
            false,
        ),
    }
}

/// JSON sent when a backup job goes into alert or back to normal.
fn backup_body(job: &str, name: &str, problem: Option<&str>, at_ms: i64) -> Value {
    json!({
        "type": "backup",
        "backup": {
            "job": job,
            "name": name,
            "ok": problem.is_none(),
            "problem": problem,
            "at_ms": at_ms,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of a backup alert.
fn backup_vars(w: &Words, name: &str, problem: Option<&str>, at_ms: i64) -> Vars {
    let etat = if problem.is_some() {
        "notifications.backupFailed"
    } else {
        "notifications.backupBack"
    };
    let mut vars = vec![
        ("sauvegarde", name.to_owned()),
        ("etat", w.get(etat)),
        ("erreur", problem.unwrap_or_default().to_owned()),
    ];
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message of a backup alert.
fn backup_discord(w: &Words, name: &str, problem: Option<&str>, at_ms: i64) -> Value {
    match problem {
        Some(problem) => discord_message(
            w.fill("notifications.backupFailedTitle", &[("backup", name)]),
            0xEF_44_44,
            problem.to_owned(),
            at_ms,
            false,
        ),
        None => discord_message(
            w.fill("notifications.backupBackTitle", &[("backup", name)]),
            0x22_C5_5E,
            w.get("notifications.backupBackText"),
            at_ms,
            false,
        ),
    }
}

/// Name of `camera` (its identifier when it has none).
async fn camera_name(shared: &Shared, camera: &rustnvr_core::CameraId) -> String {
    shared
        .state
        .lock()
        .await
        .configs
        .iter()
        .find(|c| c.id == *camera)
        .and_then(|c| c.name.clone())
        .unwrap_or_else(|| camera.as_str().to_owned())
}

/// Whether the notifications of the detections of `camera` are muted (its
/// « Notifications » switch is off). Failures still go through.
async fn muted(shared: &Shared, camera: &rustnvr_core::CameraId) -> bool {
    shared
        .state
        .lock()
        .await
        .motion
        .get(camera)
        .is_some_and(|m| m.mute_notifications)
}

/// The « at most one notification every N minutes per camera » of each
/// webhook: the first event of a camera goes through with all its calls
/// (motion, objects, end), the next ones within the wait are left out
/// whole; line crossings are counted apart.
#[derive(Default)]
struct Cooldowns {
    /// Last call let through, per webhook, camera, and events / crossings.
    last: HashMap<(String, String, bool), Instant>,
    /// Whether the calls of an event go through, per webhook.
    decided: HashMap<(String, i64), bool>,
}

impl Cooldowns {
    /// Whether `hook` may be called about `event` (decided at its first call).
    fn event(&mut self, hook: &WebhookConfig, event: &DetectionEvent, now: Instant) -> bool {
        if hook.cooldown_minutes == 0 {
            return true;
        }
        let key = (Queues::key(hook), event.id);
        if let Some(ok) = self.decided.get(&key) {
            return *ok;
        }
        let ok = self.fresh(hook, event.camera.as_str(), false, now);
        if self.decided.len() > FOLLOWED {
            self.decided.clear();
        }
        self.decided.insert(key, ok);
        ok
    }

    /// Whether `hook` may be called about a crossing of `camera`.
    fn crossing(&mut self, hook: &WebhookConfig, camera: &str, now: Instant) -> bool {
        hook.cooldown_minutes == 0 || self.fresh(hook, camera, true, now)
    }

    fn fresh(&mut self, hook: &WebhookConfig, camera: &str, crossing: bool, now: Instant) -> bool {
        let key = (Queues::key(hook), camera.to_owned(), crossing);
        let wait = Duration::from_secs(u64::from(hook.cooldown_minutes) * 60);
        match self.last.get(&key) {
            Some(at) if now.saturating_duration_since(*at) < wait => false,
            _ => {
                self.last.insert(key, now);
                true
            }
        }
    }
}

/// The calls waiting for each webhook (one queue and one sending task per
/// webhook name and address).
struct Queues {
    queues: HashMap<String, mpsc::Sender<Call>>,
    cancel: CancellationToken,
}

impl Queues {
    fn key(h: &WebhookConfig) -> String {
        format!("{}\n{}", h.name, h.url)
    }

    /// Ends the tasks of the webhooks removed or changed.
    fn keep(&mut self, hooks: &[WebhookConfig]) {
        self.queues
            .retain(|k, _| hooks.iter().any(|h| Self::key(h) == *k));
    }

    fn push(&mut self, hook: &WebhookConfig, body: Body) {
        let cancel = &self.cancel;
        let tx = self.queues.entry(Self::key(hook)).or_insert_with(|| {
            let (tx, rx) = mpsc::channel(QUEUE);
            tokio::spawn(send_calls(rx, cancel.child_token()));
            tx
        });
        let call = Call {
            hook: hook.clone(),
            body,
        };
        if tx.try_send(call).is_err() {
            warn!(webhook = %hook.name, "webhook queue full: call dropped");
        }
    }
}

/// A camera is reported offline once its main stream has been down this
/// long: a reconnection of a few seconds is not worth a message.
const OFFLINE_AFTER: Duration = Duration::from_secs(60);
/// How often cameras down for long enough are looked for.
const AVAILABILITY_CHECK: Duration = Duration::from_secs(5);

/// Main stream of one camera, as followed for the « camera » calls.
struct Watch {
    online: bool,
    /// Since when it is online, or offline.
    since: Instant,
    /// Its going offline was announced (and its return will be).
    reported: bool,
    /// Last connection error (never contains credentials).
    error: Option<String>,
}

/// A camera went offline (for [`OFFLINE_AFTER`]) or came back after that.
#[derive(Debug, PartialEq)]
enum CameraChange {
    Offline {
        camera: CameraId,
        error: Option<String>,
        down_for: Duration,
    },
    Online {
        camera: CameraId,
        down_for: Duration,
    },
}

impl CameraChange {
    fn camera(&self) -> &CameraId {
        match self {
            CameraChange::Offline { camera, .. } | CameraChange::Online { camera, .. } => camera,
        }
    }
}

/// Availability of the cameras: offline once their main stream has been
/// down for [`OFFLINE_AFTER`], back online only after that was reported.
#[derive(Default)]
struct Availability {
    cameras: HashMap<CameraId, Watch>,
}

impl Availability {
    /// New state of the main stream of `camera`; its return, if announced.
    fn state(
        &mut self,
        camera: &CameraId,
        state: &StreamState,
        now: Instant,
    ) -> Option<CameraChange> {
        if matches!(state, StreamState::Stopped) {
            // Disabled, removed or shutting down: not a failure.
            self.cameras.remove(camera);
            return None;
        }
        let w = self.cameras.entry(camera.clone()).or_insert(Watch {
            online: false,
            since: now,
            reported: false,
            error: None,
        });
        if state.is_streaming() {
            let change = w.reported.then(|| CameraChange::Online {
                camera: camera.clone(),
                down_for: now.saturating_duration_since(w.since),
            });
            if !w.online {
                *w = Watch {
                    online: true,
                    since: now,
                    reported: false,
                    error: None,
                };
            }
            return change;
        }
        if w.online {
            w.online = false;
            w.since = now;
        }
        if let StreamState::Retrying { error, .. } = state {
            w.error = Some(error.clone());
        }
        None
    }

    /// Cameras down for [`OFFLINE_AFTER`] and not reported yet.
    fn due(&mut self, now: Instant) -> Vec<CameraChange> {
        let mut out = Vec::new();
        for (camera, w) in &mut self.cameras {
            let down_for = now.saturating_duration_since(w.since);
            if !w.online && !w.reported && down_for >= OFFLINE_AFTER {
                w.reported = true;
                out.push(CameraChange::Offline {
                    camera: camera.clone(),
                    error: w.error.clone(),
                    down_for,
                });
            }
        }
        out
    }
}

/// Whether a webhook wants the « camera » calls of `camera` (its objects
/// filter does not apply).
fn wants_camera(hook: &WebhookConfig, camera: &str) -> bool {
    wants_about(hook, WebhookEvent::Camera, camera)
}

/// Whether a webhook wants the calls of `kind` about `camera`, whatever its
/// objects filter.
fn wants_about(hook: &WebhookConfig, kind: WebhookEvent, camera: &str) -> bool {
    hook.enabled
        && hook.events.contains(&kind)
        && (hook.cameras.is_empty() || hook.cameras.iter().any(|c| c == camera))
}

/// The recording of a camera failed, or works again after a failure.
#[derive(Debug, PartialEq)]
enum RecordingChange {
    Failed {
        camera: CameraId,
        error: String,
    },
    Back {
        camera: CameraId,
        failed_for: Duration,
        /// Write failures in the meantime (the recorder retries, waiting
        /// longer each time).
        errors: u32,
    },
}

impl RecordingChange {
    fn camera(&self) -> &CameraId {
        match self {
            RecordingChange::Failed { camera, .. } | RecordingChange::Back { camera, .. } => camera,
        }
    }
}

/// Cameras whose recording failed: since when and how many times. Only the
/// first failure is announced (the recorder retries by itself, a full disk
/// would otherwise send a call at each try), then the first segment written
/// again.
#[derive(Default)]
struct Failures {
    cameras: HashMap<CameraId, (Instant, u32)>,
}

impl Failures {
    /// A write failure of `camera`: announced if it is the first one.
    fn error(&mut self, camera: &CameraId, error: &str, now: Instant) -> Option<RecordingChange> {
        if let Some((_, errors)) = self.cameras.get_mut(camera) {
            *errors = errors.saturating_add(1);
            return None;
        }
        self.cameras.insert(camera.clone(), (now, 1));
        Some(RecordingChange::Failed {
            camera: camera.clone(),
            error: error.to_owned(),
        })
    }

    /// A segment of `camera` was written: its return, after a failure.
    fn segment(&mut self, camera: &CameraId, now: Instant) -> Option<RecordingChange> {
        let (since, errors) = self.cameras.remove(camera)?;
        Some(RecordingChange::Back {
            camera: camera.clone(),
            failed_for: now.saturating_duration_since(since),
            errors,
        })
    }
}

/// JSON sent when the recording of a camera fails or works again.
fn recording_body(change: &RecordingChange, camera_name: &str, at_ms: i64) -> Value {
    let (ok, error, failed_for, errors) = match change {
        RecordingChange::Failed { error, .. } => (false, Some(error.as_str()), None, 1),
        RecordingChange::Back {
            failed_for, errors, ..
        } => (true, None, Some(failed_for), *errors),
    };
    json!({
        "type": "recording",
        "camera": change.camera().as_str(),
        "camera_name": camera_name,
        "recording": {
            "ok": ok,
            "at_ms": at_ms,
            "error": error,
            "errors": errors,
            "failed_ms": failed_for.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of the recording of a camera failing or working again.
fn recording_vars(w: &Words, change: &RecordingChange, camera_name: &str, at_ms: i64) -> Vars {
    let (etat, error, failed_for, errors) = match change {
        RecordingChange::Failed { error, .. } => {
            ("notifications.recordingFailed", w.problem(error), None, 1)
        }
        RecordingChange::Back {
            failed_for, errors, ..
        } => (
            "notifications.recordingBack",
            String::new(),
            Some(*failed_for),
            *errors,
        ),
    };
    let mut vars = vec![
        ("camera", camera_name.to_owned()),
        ("etat", w.get(etat)),
        ("erreur", error),
        ("echecs", errors.to_string()),
        (
            "duree",
            failed_for
                .map(|d| duration_text(millis(d)))
                .unwrap_or_default(),
        ),
    ];
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message when the recording of a camera fails or works again.
fn recording_discord(w: &Words, change: &RecordingChange, camera_name: &str, at_ms: i64) -> Value {
    match change {
        RecordingChange::Failed { error, .. } => discord_message(
            w.fill(
                "notifications.recordingFailedTitle",
                &[("camera", camera_name)],
            ),
            0xEF_44_44,
            w.fill(
                "notifications.recordingFailedText",
                &[("error", &w.problem(error))],
            ),
            at_ms,
            false,
        ),
        RecordingChange::Back {
            failed_for, errors, ..
        } => {
            let text = if *errors > 1 {
                "notifications.recordingBackTextMany"
            } else {
                "notifications.recordingBackText"
            };
            discord_message(
                w.fill(
                    "notifications.recordingBackTitle",
                    &[("camera", camera_name)],
                ),
                0x22_C5_5E,
                w.fill(
                    text,
                    &[
                        ("duration", &duration_text(millis(*failed_for))),
                        ("count", &errors.to_string()),
                    ],
                ),
                at_ms,
                false,
            )
        }
    }
}

/// How a frozen, covered or normal again picture is said: its state, the
/// title and the text of its message.
fn picture_keys(problem: Option<PictureProblem>) -> (&'static str, &'static str, &'static str) {
    match problem {
        Some(PictureProblem::Frozen) => (
            "notifications.pictureFrozen",
            "notifications.pictureFrozenTitle",
            "notifications.pictureFrozenText",
        ),
        Some(PictureProblem::Covered) => (
            "notifications.pictureCovered",
            "notifications.pictureCoveredTitle",
            "notifications.pictureCoveredText",
        ),
        Some(PictureProblem::Moved) => (
            "notifications.pictureMoved",
            "notifications.pictureMovedTitle",
            "notifications.pictureMovedText",
        ),
        None => (
            "notifications.pictureBack",
            "notifications.pictureBackTitle",
            "notifications.pictureBackText",
        ),
    }
}

/// JSON sent when the picture of a camera goes wrong or is right again.
fn picture_body(
    camera: &CameraId,
    camera_name: &str,
    problem: Option<PictureProblem>,
    at_ms: i64,
) -> Value {
    json!({
        "type": "picture",
        "camera": camera.as_str(),
        "camera_name": camera_name,
        "picture": {
            "ok": problem.is_none(),
            "problem": problem.map(PictureProblem::as_str),
            "at_ms": at_ms,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of the picture of a camera going wrong or right again (those
/// of « camera offline », for the same custom message).
fn picture_vars(w: &Words, camera_name: &str, problem: Option<PictureProblem>, at_ms: i64) -> Vars {
    let (etat, _, text) = picture_keys(problem);
    let mut vars = vec![
        ("camera", camera_name.to_owned()),
        ("etat", w.get(etat)),
        ("erreur", problem.map(|_| w.get(text)).unwrap_or_default()),
        ("duree", String::new()),
    ];
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message when the picture of a camera goes wrong or is right again.
fn picture_discord(
    w: &Words,
    camera_name: &str,
    problem: Option<PictureProblem>,
    at_ms: i64,
) -> Value {
    let (_, title, text) = picture_keys(problem);
    let colour = if problem.is_some() {
        0xEF_44_44
    } else {
        0x22_C5_5E
    };
    discord_message(
        w.fill(title, &[("camera", camera_name)]),
        colour,
        w.get(text),
        at_ms,
        false,
    )
}

/// Object recognition is reported failing after this many failures in a row.
const AI_FAILURES: u32 = 3;

/// Object recognition failed [`AI_FAILURES`] times in a row, or works again
/// after that was reported.
#[derive(Debug, PartialEq)]
enum AiChange {
    Failed { error: String, failures: u32 },
    Back { failed_for: Duration },
}

/// Follows the health of object recognition (looked at every few seconds).
#[derive(Default)]
struct AiWatch {
    /// Since when it fails, once reported.
    reported: Option<Instant>,
}

impl AiWatch {
    /// `health`: that of the recognition in effect, `None` when it is off.
    fn check(&mut self, health: Option<&rustnvr_ai::AiHealth>, now: Instant) -> Option<AiChange> {
        let Some(h) = health else {
            // Switched off: nothing more to say.
            self.reported = None;
            return None;
        };
        match self.reported {
            None if h.failures >= AI_FAILURES => {
                self.reported = Some(h.failing_since.unwrap_or(now));
                Some(AiChange::Failed {
                    error: h.error.clone().unwrap_or_default(),
                    failures: h.failures,
                })
            }
            Some(since) if h.failures == 0 && h.last_ok.is_some() => {
                self.reported = None;
                Some(AiChange::Back {
                    failed_for: now.saturating_duration_since(since),
                })
            }
            _ => None,
        }
    }
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// JSON sent when object recognition fails or works again.
fn ai_body(change: &AiChange, at_ms: i64) -> Value {
    let (ok, error, failures, failed_for) = match change {
        AiChange::Failed { error, failures } => (false, Some(error.as_str()), *failures, None),
        AiChange::Back { failed_for } => (true, None, 0, Some(millis(*failed_for))),
    };
    json!({
        "type": "ai",
        "ai": {
            "ok": ok,
            "at_ms": at_ms,
            "error": error,
            "failures": failures,
            "failed_ms": failed_for,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of object recognition failing or working again.
fn ai_vars(w: &Words, change: &AiChange, at_ms: i64) -> Vars {
    let mut vars = match change {
        AiChange::Failed { error, failures } => vec![
            ("etat", w.get("notifications.aiFailed")),
            ("erreur", error.clone()),
            ("echecs", failures.to_string()),
            ("duree", String::new()),
        ],
        AiChange::Back { failed_for } => vec![
            ("etat", w.get("notifications.aiBack")),
            ("erreur", String::new()),
            ("echecs", String::new()),
            ("duree", duration_text(millis(*failed_for))),
        ],
    };
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message when object recognition fails or works again.
fn ai_discord(w: &Words, change: &AiChange, at_ms: i64) -> Value {
    match change {
        AiChange::Failed { error, failures } => discord_message(
            w.get("notifications.aiFailedTitle"),
            0xEF_44_44,
            w.fill(
                "notifications.aiFailedText",
                &[("count", &failures.to_string()), ("error", error)],
            ),
            at_ms,
            false,
        ),
        AiChange::Back { failed_for } => discord_message(
            w.get("notifications.aiBackTitle"),
            0x22_C5_5E,
            w.fill(
                "notifications.aiBackText",
                &[("duration", &duration_text(millis(*failed_for)))],
            ),
            at_ms,
            false,
        ),
    }
}

/// JSON sent when a camera goes offline or comes back.
fn camera_body(change: &CameraChange, camera_name: &str, at_ms: i64) -> Value {
    let (online, down_for, error) = match change {
        CameraChange::Offline {
            down_for, error, ..
        } => (false, down_for, error.as_deref()),
        CameraChange::Online { down_for, .. } => (true, down_for, None),
    };
    json!({
        "type": "camera",
        "camera": change.camera().as_str(),
        "camera_name": camera_name,
        "camera_state": {
            "online": online,
            "at_ms": at_ms,
            "offline_ms": u64::try_from(down_for.as_millis()).unwrap_or(u64::MAX),
            "error": error,
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Variables of a camera going offline or coming back.
fn camera_vars(w: &Words, change: &CameraChange, camera_name: &str, at_ms: i64) -> Vars {
    let (etat, error, down_for) = match change {
        CameraChange::Offline {
            error, down_for, ..
        } => ("notifications.cameraOffline", error.as_deref(), down_for),
        CameraChange::Online { down_for, .. } => ("notifications.cameraBack", None, down_for),
    };
    let mut vars = vec![
        ("camera", camera_name.to_owned()),
        ("etat", w.get(etat)),
        ("erreur", error.unwrap_or_default().to_owned()),
        ("duree", duration_text(millis(*down_for))),
    ];
    vars.extend(when_vars(w, at_ms));
    vars
}

/// Discord message when a camera goes offline or comes back.
fn camera_discord(w: &Words, change: &CameraChange, camera_name: &str, at_ms: i64) -> Value {
    match change {
        CameraChange::Offline {
            down_for, error, ..
        } => {
            let mut text = w.fill(
                "notifications.cameraOfflineText",
                &[("duration", &duration_text(millis(*down_for)))],
            );
            if let Some(e) = error {
                text.push('\n');
                text.push_str(&w.fill("notifications.lastError", &[("error", e)]));
            }
            discord_message(
                w.fill(
                    "notifications.cameraOfflineTitle",
                    &[("camera", camera_name)],
                ),
                0xEF_44_44,
                text,
                at_ms,
                false,
            )
        }
        CameraChange::Online { down_for, .. } => discord_message(
            w.fill("notifications.cameraBackTitle", &[("camera", camera_name)]),
            0x22_C5_5E,
            w.fill(
                "notifications.cameraBackText",
                &[("duration", &duration_text(millis(*down_for)))],
            ),
            at_ms,
            false,
        ),
    }
}

/// The words of the messages in `language` (files read off the runtime).
async fn words(shared: &Shared, language: Option<String>) -> Arc<Words> {
    let dir = shared.lang_dir();
    tokio::task::spawn_blocking(move || Words::load(language.as_deref(), dir.as_deref()))
        .await
        .map(Arc::new)
        .unwrap_or_default()
}

/// Follows the events and queues the calls.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut queues = Queues {
        queues: HashMap::new(),
        cancel: cancel.clone(),
    };
    let mut events = shared.engine.events.subscribe();
    let mut sent: HashMap<i64, Sent> = HashMap::new();
    let mut availability = Availability::default();
    let mut failures = Failures::default();
    let mut ai_watch = AiWatch::default();
    let mut cooldowns = Cooldowns::default();
    let mut ticker = tokio::time::interval(AVAILABILITY_CHECK);
    // Clips are made off the loop (they wait for the recordings), then queued.
    let (clip_tx, mut clips) = mpsc::channel::<(WebhookConfig, Body)>(16);
    // Journeys between cameras, followed here too: an event is known to
    // join one as soon as its objects are, before it is called.
    let mut trips = Trips::default();
    let mut language = shared.general().language;
    let mut w = words(&shared, language.clone()).await;
    loop {
        let event = tokio::select! {
            _ = cancel.cancelled() => return,
            Some((hook, body)) = clips.recv() => {
                queues.push(&hook, body);
                continue;
            }
            _ = ticker.tick() => None,
            e = events.recv() => match e {
                Ok(e @ (NvrEvent::Detection(_)
                    | NvrEvent::Crossing { .. }
                    | NvrEvent::StorageState { .. }
                    | NvrEvent::BackupState { .. }
                    | NvrEvent::RecorderError { .. }
                    | NvrEvent::SegmentFinished(_)
                    | NvrEvent::PictureState { .. }
                    | NvrEvent::EventClip { state: EventClipState::Ready { .. }, .. }
                    | NvrEvent::Timelapse(_)
                    | NvrEvent::Described { .. }
                    | NvrEvent::Face { .. }
                    | NvrEvent::StreamState { role: StreamRole::Main, .. })) => Some(e),
                Ok(_) => continue,
                Err(RecvError::Lagged(n)) => {
                    warn!(skipped = n, "webhooks lagging behind the events");
                    continue;
                }
                Err(RecvError::Closed) => return,
            },
        };
        // Followed even without webhooks, to be right when one is added.
        let now = Instant::now();
        let changes = match &event {
            None => availability.due(now),
            Some(NvrEvent::StreamState { camera, state, .. }) => {
                availability.state(camera, state, now).into_iter().collect()
            }
            Some(_) => Vec::new(),
        };
        let recording = match &event {
            Some(NvrEvent::RecorderError {
                camera, message, ..
            }) => failures.error(camera, message, now),
            Some(NvrEvent::SegmentFinished(s)) => failures.segment(&s.camera, now),
            _ => None,
        };
        let ai = match &event {
            None => ai_watch.check(shared.ai().map(|a| a.health()).as_ref(), now),
            Some(_) => None,
        };
        match &ai {
            Some(AiChange::Failed { error, failures }) => {
                warn!(failures, %error, "object recognition keeps failing");
            }
            Some(AiChange::Back { .. }) => info!("object recognition works again"),
            None => {}
        }
        let arrows = super::journeys::settings(&shared);
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let (ended_trips, held_clips) = match &event {
            None => (trips.close(&arrows, now_ms), trips.due(now)),
            Some(NvrEvent::Detection(e)) => {
                trips.event(e, &arrows, now_ms);
                (Vec::new(), Vec::new())
            }
            Some(_) => (Vec::new(), Vec::new()),
        };
        let hooks = shared
            .webhooks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Webhooks removed or changed: their task ends with their queue.
        queues.keep(&hooks);
        if hooks.iter().all(|h| !h.enabled) {
            continue;
        }
        // Another language chosen meanwhile: the next messages are in it.
        let chosen = shared.general().language;
        if chosen != language {
            w = words(&shared, chosen.clone()).await;
            language = chosen;
        }
        // Clips held for a journey that did not come: sent now.
        for held in held_clips {
            tokio::spawn(send_clip(
                shared.clone(),
                w.clone(),
                held.event,
                held.camera_name,
                held.hooks,
                clip_tx.clone(),
            ));
        }
        for trip in ended_trips {
            send_journey(&shared, &w, &hooks, trip, &mut queues, &clip_tx).await;
        }
        for change in changes {
            let camera = change.camera();
            let name = camera_name(&shared, camera).await;
            let at_ms = jiff::Timestamp::now().as_millisecond();
            for hook in hooks.iter().filter(|h| wants_camera(h, camera.as_str())) {
                let body = if gets_messages(hook) {
                    message(
                        hook,
                        WebhookEvent::Camera,
                        camera_discord(&w, &change, &name, at_ms),
                        None,
                        &camera_vars(&w, &change, &name, at_ms),
                    )
                } else {
                    Body::Json(camera_body(&change, &name, at_ms))
                };
                queues.push(hook, body);
            }
        }
        if let Some(change) = recording {
            let camera = change.camera();
            let name = camera_name(&shared, camera).await;
            let at_ms = jiff::Timestamp::now().as_millisecond();
            for hook in hooks
                .iter()
                .filter(|h| wants_about(h, WebhookEvent::Recording, camera.as_str()))
            {
                let body = if gets_messages(hook) {
                    message(
                        hook,
                        WebhookEvent::Recording,
                        recording_discord(&w, &change, &name, at_ms),
                        None,
                        &recording_vars(&w, &change, &name, at_ms),
                    )
                } else {
                    Body::Json(recording_body(&change, &name, at_ms))
                };
                queues.push(hook, body);
            }
        }
        if let Some(change) = ai {
            let at_ms = jiff::Timestamp::now().as_millisecond();
            for hook in hooks
                .iter()
                .filter(|h| h.enabled && h.events.contains(&WebhookEvent::Ai))
            {
                let body = if gets_messages(hook) {
                    message(
                        hook,
                        WebhookEvent::Ai,
                        ai_discord(&w, &change, at_ms),
                        None,
                        &ai_vars(&w, &change, at_ms),
                    )
                } else {
                    Body::Json(ai_body(&change, at_ms))
                };
                queues.push(hook, body);
            }
        }
        let Some(event) = event else { continue };
        let event = match event {
            NvrEvent::Detection(e) => e,
            NvrEvent::EventClip {
                event,
                state: EventClipState::Ready { url, bytes },
            } => {
                if muted(&shared, &event.camera).await {
                    continue;
                }
                let name = camera_name(&shared, &event.camera).await;
                for hook in hooks
                    .iter()
                    .filter(|h| !gets_messages(h) && wanted(h, WebhookEvent::Clip, &event))
                {
                    queues.push(hook, Body::Json(clip_body(&event, &name, &url, bytes)));
                }
                continue;
            }
            NvrEvent::Described { event, picture } => {
                if muted(&shared, &event.camera).await {
                    continue;
                }
                let name = camera_name(&shared, &event.camera).await;
                for hook in hooks
                    .iter()
                    .filter(|h| wanted(h, WebhookEvent::Description, &event))
                {
                    // The picture the model was given, as it saw it.
                    let jpeg = hook.image.then_some(&picture);
                    queues.push(hook, request(&w, hook, "description", &event, &name, jpeg));
                }
                continue;
            }
            NvrEvent::Timelapse(t) => {
                if muted(&shared, &t.camera).await {
                    continue;
                }
                let name = camera_name(&shared, &t.camera).await;
                for hook in hooks.iter().filter(|h| {
                    !gets_messages(h) && wants_about(h, WebhookEvent::Timelapse, t.camera.as_str())
                }) {
                    queues.push(hook, Body::Json(timelapse_body(&t, &name)));
                }
                continue;
            }
            NvrEvent::Face {
                camera,
                event_id,
                person: _,
                name: person_name,
                score,
                at_ms,
            } => {
                // Honours the camera's « Notifications » switch.
                if muted(&shared, &camera).await {
                    continue;
                }
                let camera_name = camera_name(&shared, &camera).await;
                let call = FaceCall {
                    camera: camera.as_str(),
                    camera_name: &camera_name,
                    person: person_name.as_deref(),
                    event_id,
                    score,
                    at_ms,
                };
                for hook in hooks.iter().filter(|h| {
                    wants_about(h, WebhookEvent::Face, call.camera) && in_schedule(h, at_ms)
                }) {
                    let body = if gets_messages(hook) {
                        message(
                            hook,
                            WebhookEvent::Face,
                            face_discord(&w, &call),
                            None,
                            &face_vars(&w, &call),
                        )
                    } else {
                        Body::Json(face_body(&call))
                    };
                    queues.push(hook, body);
                }
                continue;
            }
            NvrEvent::Crossing {
                camera,
                line,
                forward,
                at_ms,
                today,
                object,
                picture,
            } => {
                if muted(&shared, &camera).await {
                    continue;
                }
                let name = camera_name(&shared, &camera).await;
                let call = CrossingCall {
                    camera: camera.as_str(),
                    camera_name: &name,
                    line: &line,
                    forward,
                    at_ms,
                    today,
                    object: object.as_deref(),
                };
                for hook in hooks.iter().filter(|h| {
                    wants_crossing(h, call.camera, call.object)
                        && in_schedule(h, at_ms)
                        && cooldowns.crossing(h, call.camera, now)
                }) {
                    let jpeg = picture.as_ref().filter(|_| hook.image);
                    let body = if gets_messages(hook) {
                        message(
                            hook,
                            WebhookEvent::Crossing,
                            crossing_discord(&w, &call, jpeg.is_some()),
                            jpeg.cloned(),
                            &crossing_vars(&w, &call),
                        )
                    } else {
                        Body::Json(crossing_body(&call, jpeg.map(|b| &b[..])))
                    };
                    queues.push(hook, body);
                }
                continue;
            }
            NvrEvent::PictureState { camera, problem } => {
                let name = camera_name(&shared, &camera).await;
                let at_ms = jiff::Timestamp::now().as_millisecond();
                for hook in hooks.iter().filter(|h| wants_camera(h, camera.as_str())) {
                    let body = if gets_messages(hook) {
                        message(
                            hook,
                            WebhookEvent::Camera,
                            picture_discord(&w, &name, problem, at_ms),
                            None,
                            &picture_vars(&w, &name, problem, at_ms),
                        )
                    } else {
                        Body::Json(picture_body(&camera, &name, problem, at_ms))
                    };
                    queues.push(hook, body);
                }
                continue;
            }
            NvrEvent::BackupState { job, name, problem } => {
                let at_ms = jiff::Timestamp::now().as_millisecond();
                for hook in hooks
                    .iter()
                    .filter(|h| h.enabled && h.events.contains(&WebhookEvent::Backup))
                {
                    let body = if gets_messages(hook) {
                        message(
                            hook,
                            WebhookEvent::Backup,
                            backup_discord(&w, &name, problem.as_deref(), at_ms),
                            None,
                            &backup_vars(&w, &name, problem.as_deref(), at_ms),
                        )
                    } else {
                        Body::Json(backup_body(&job, &name, problem.as_deref(), at_ms))
                    };
                    queues.push(hook, body);
                }
                continue;
            }
            NvrEvent::StorageState {
                destination,
                name,
                problem,
            } => {
                let at_ms = jiff::Timestamp::now().as_millisecond();
                for hook in hooks
                    .iter()
                    .filter(|h| h.enabled && h.events.contains(&WebhookEvent::Storage))
                {
                    let body = if gets_messages(hook) {
                        message(
                            hook,
                            WebhookEvent::Storage,
                            storage_discord(&w, &name, problem.as_deref(), at_ms),
                            None,
                            &storage_vars(&w, &name, problem.as_deref(), at_ms),
                        )
                    } else {
                        Body::Json(storage_body(&destination, &name, problem.as_deref(), at_ms))
                    };
                    queues.push(hook, body);
                }
                continue;
            }
            _ => continue,
        };
        if muted(&shared, &event.camera).await {
            continue;
        }
        forget_old(&mut sent, event.id);
        let state = sent.entry(event.id).or_default();
        let mut kinds = Vec::new();
        if event.has_thumbnail && !state.motion {
            state.motion = true;
            kinds.push(WebhookEvent::Motion);
        }
        // With the picture, after « motion »: what a camera detects itself
        // is there before the thumbnail (the AI finds its objects after).
        // Again when a new kind of object joins the event.
        let fresh = if event.has_thumbnail {
            new_kinds(&mut state.objects, &event.objects)
        } else {
            Vec::new()
        };
        if !fresh.is_empty() {
            kinds.push(WebhookEvent::Objects);
        }
        if event.end_ms.is_some() && !state.ended {
            state.ended = true;
            kinds.push(WebhookEvent::End);
        }
        if kinds.is_empty() {
            continue;
        }
        let camera_name = camera_name(&shared, &event.camera).await;
        // The next cameras of a journey: silent for the webhooks grouping
        // journeys (one message at its end).
        let follower = trips.follower(event.id);
        let calls = |h: &WebhookConfig| !(h.journeys && follower);
        if event.end_ms.is_some() {
            let (held, wanting): (Vec<WebhookConfig>, Vec<WebhookConfig>) = hooks
                .iter()
                .filter(|h| calls(h) && wants_clip(h, &event) && cooldowns.event(h, &event, now))
                // Once, even when the event comes again after its end.
                .filter(|h| {
                    let key = Queues::key(h);
                    let new = !state.clips.contains(&key);
                    if new {
                        state.clips.push(key);
                    }
                    new
                })
                .cloned()
                .partition(|h| h.journeys && arrows.involves(event.camera.as_str()));
            if !wanting.is_empty() {
                tokio::spawn(send_clip(
                    shared.clone(),
                    w.clone(),
                    event.clone(),
                    camera_name.clone(),
                    wanting,
                    clip_tx.clone(),
                ));
            }
            // A journey may start here: its video, rather than this one.
            if !held.is_empty() {
                let wait = arrows.longest_from(event.camera.as_str());
                trips.hold(Held {
                    due: now
                        + Duration::from_millis(u64::try_from(wait).unwrap_or(0))
                        + HELD_MARGIN,
                    event: event.clone(),
                    camera_name: camera_name.clone(),
                    hooks: held,
                });
            }
        }
        for kind in kinds {
            let targets: Vec<&WebhookConfig> = hooks
                .iter()
                .filter(|h| {
                    calls(h)
                        // The video is its only message about the event.
                        && !video_only(h)
                        && wanted(h, kind, &event)
                        && (kind != WebhookEvent::Objects || wants_kinds(h, &fresh))
                        && cooldowns.event(h, &event, now)
                })
                .collect();
            if targets.is_empty() {
                continue;
            }
            let image = if kind != WebhookEvent::End && targets.iter().any(|h| h.image) {
                picture(&shared, kind, &event).await.map(Bytes::from)
            } else {
                None
            };
            for hook in targets {
                let jpeg = image.as_ref().filter(|_| hook.image);
                queues.push(
                    hook,
                    request(&w, hook, kind_name(kind), &event, &camera_name, jpeg),
                );
            }
        }
    }
}

/// The clip of the first camera of a possible journey is held this long
/// after the delay of its arrows (time for the AI on the next camera).
const HELD_MARGIN: Duration = Duration::from_secs(15);

/// A clip held until its event is known to start no journey.
struct Held {
    due: Instant,
    event: DetectionEvent,
    camera_name: String,
    hooks: Vec<WebhookConfig>,
}

/// Journeys between cameras, as the webhooks see them.
#[derive(Default)]
struct Trips {
    linker: super::journeys::Linker,
    /// Events of a journey of two cameras or more.
    members: std::collections::HashSet<i64>,
    /// Those after its first camera.
    followers: std::collections::HashSet<i64>,
    held: Vec<Held>,
}

impl Trips {
    fn event(
        &mut self,
        e: &DetectionEvent,
        arrows: &rustnvr_core::journey::JourneySettings,
        now_ms: i64,
    ) {
        if self.members.len() > FOLLOWED * 4 {
            self.members.clear();
            self.followers.clear();
        }
        for action in self.linker.event(e, arrows, now_ms) {
            if let super::journeys::Action::Store { events, journey } = action {
                for id in events {
                    self.members.insert(id);
                    if id != journey {
                        self.followers.insert(id);
                    }
                }
            }
        }
    }

    fn close(
        &mut self,
        arrows: &rustnvr_core::journey::JourneySettings,
        now_ms: i64,
    ) -> Vec<rustnvr_core::journey::JourneyUpdate> {
        self.linker.close(arrows, now_ms)
    }

    /// Whether event `id` came after the first camera of a journey.
    fn follower(&self, id: i64) -> bool {
        self.followers.contains(&id)
    }

    fn hold(&mut self, held: Held) {
        if self.held.len() < FOLLOWED {
            self.held.push(held);
        }
    }

    /// The held clips whose event started no journey, once due; those of a
    /// journey are dropped (its video replaces them).
    fn due(&mut self, now: Instant) -> Vec<Held> {
        let (due, kept): (Vec<Held>, Vec<Held>) = self.held.drain(..).partition(|h| now >= h.due);
        self.held = kept;
        due.into_iter()
            .filter(|h| !self.members.contains(&h.event.id))
            .collect()
    }
}

/// Whether `hook` sums up the journey `trip` at its end. `audible`: the
/// cameras of the journey whose notifications are not muted; a muted camera
/// does not silence the others (its own step stays in the message).
fn wants_journey(
    hook: &WebhookConfig,
    trip: &rustnvr_core::journey::JourneyUpdate,
    audible: &[&str],
) -> bool {
    let Some(first) = trip.steps.first() else {
        return false;
    };
    hook.enabled
        && hook.journeys
        && hook.events.contains(&WebhookEvent::Objects)
        && in_schedule(hook, first.start_ms)
        && audible
            .iter()
            .any(|a| hook.cameras.is_empty() || hook.cameras.iter().any(|c| c == a))
        && (hook.objects.is_empty() || hook.objects.contains(&trip.label))
}

/// How long a journey lasted, when it is known.
fn trip_duration(trip: &rustnvr_core::journey::JourneyUpdate) -> Option<i64> {
    let first = trip.steps.first()?;
    let end = trip.steps.iter().filter_map(|s| s.end_ms).max()?;
    Some(end - first.start_ms)
}

/// The message of a journey (a Discord message, rendered for ntfy and
/// Telegram).
fn journey_discord(
    w: &Words,
    trip: &rustnvr_core::journey::JourneyUpdate,
    names: &[String],
) -> Value {
    let start = trip.steps.first().map_or(0, |s| s.start_ms);
    let heure = when_vars(w, start)
        .into_iter()
        .find(|(n, _)| *n == "heure")
        .map(|(_, v)| v)
        .unwrap_or_default();
    let mut details = vec![heure];
    match trip.direction {
        Some(rustnvr_core::journey::JourneyDirection::Arrival) => {
            details.push(w.get("notifications.arrival"))
        }
        Some(rustnvr_core::journey::JourneyDirection::Departure) => {
            details.push(w.get("notifications.departure"))
        }
        None => {}
    }
    if let Some(ms) = trip_duration(trip) {
        details.push(duration_text(ms));
    }
    json!({
        "username": "RustNVR",
        "embeds": [{
            "title": w.fill("notifications.journeyTitle", &[("object", &w.object(&trip.label))]),
            "description": format!("{}\n{}", names.join(" → "), details.join(" · ")),
            "color": 0x3B_82_F6,
        }],
    })
}

/// RustNVR's JSON of a journey.
fn journey_body(trip: &rustnvr_core::journey::JourneyUpdate, names: &[String]) -> Value {
    json!({
        "type": "journey",
        "journey": {
            "id": trip.id,
            "label": trip.label,
            "direction": trip.direction,
            "start_ms": trip.steps.first().map(|s| s.start_ms),
            "end_ms": trip.steps.iter().filter_map(|s| s.end_ms).max(),
            "cameras": trip.steps.iter().zip(names).map(|(s, name)| json!({
                "camera": s.camera.as_str(),
                "camera_name": name,
                "event": s.event,
                "start_ms": s.start_ms,
                "end_ms": s.end_ms,
            })).collect::<Vec<_>>(),
        },
        "rustnvr": rustnvr_core::release_version(),
    })
}

/// Sums up an ended journey for the webhooks that group journeys: its
/// message, with its video for those with `clip`.
async fn send_journey(
    shared: &Arc<Shared>,
    w: &Words,
    hooks: &[WebhookConfig],
    trip: rustnvr_core::journey::JourneyUpdate,
    queues: &mut Queues,
    clip_tx: &mpsc::Sender<(WebhookConfig, Body)>,
) {
    let mut audible = Vec::new();
    for s in &trip.steps {
        if !muted(shared, &s.camera).await {
            audible.push(s.camera.as_str());
        }
    }
    let targets: Vec<&WebhookConfig> = hooks
        .iter()
        .filter(|h| wants_journey(h, &trip, &audible))
        .collect();
    if targets.is_empty() {
        return;
    }
    let mut names = Vec::new();
    for s in &trip.steps {
        names.push(camera_name(shared, &s.camera).await);
    }
    let payload = journey_discord(w, &trip, &names);
    let mut with_video = Vec::new();
    for hook in targets {
        let delivery = delivery_of(hook);
        if !gets_messages(hook) {
            queues.push(hook, Body::Json(journey_body(&trip, &names)));
        } else if hook.clip {
            with_video.push(hook.clone());
        } else {
            queues.push(
                hook,
                Body::Message {
                    payload: payload.clone(),
                    jpeg: None,
                    delivery,
                },
            );
        }
    }
    if !with_video.is_empty() {
        tokio::spawn(send_journey_clip(
            shared.clone(),
            trip,
            names,
            payload,
            with_video,
            clip_tx.clone(),
        ));
    }
}

/// How the messages about objects are delivered for `hook` (the journeys
/// follow them).
fn delivery_of(hook: &WebhookConfig) -> Delivery {
    let chosen = hook.messages.get(&WebhookEvent::Objects);
    Delivery {
        priority: chosen.and_then(|m| m.priority),
        silent: chosen.is_some_and(|m| m.silent),
    }
}

/// Makes the video of a journey (once its recordings are finished) and
/// hands it to the webhooks with its message; the message alone if the
/// video cannot be made.
async fn send_journey_clip(
    shared: Arc<Shared>,
    trip: rustnvr_core::journey::JourneyUpdate,
    names: Vec<String>,
    payload: Value,
    hooks: Vec<WebhookConfig>,
    out: mpsc::Sender<(WebhookConfig, Body)>,
) {
    let steps: Vec<_> = trip.steps.iter().cloned().zip(names).collect();
    let parts = super::clips::journey_parts(&steps);
    let mp4 = match super::clips::journey_clip(&shared, trip.id, &parts).await {
        Ok(mp4) => Some(mp4),
        Err(e) => {
            warn!(journey = trip.id, error = %e, "journey video not made");
            None
        }
    };
    for hook in hooks {
        let delivery = delivery_of(&hook);
        let alone = Body::Message {
            payload: payload.clone(),
            jpeg: None,
            delivery,
        };
        let body = match &mp4 {
            Some(mp4) => Body::Clip {
                payload: payload.clone(),
                mp4: mp4.clone(),
                delivery,
                alert: Some(Box::new(alone)),
            },
            None => alone,
        };
        if out.send((hook, body)).await.is_err() {
            return;
        }
    }
}

/// Whether `hook` is called for the objects of `event`: it wants them and
/// one that counts was recognized.
fn wants_objects(hook: &WebhookConfig, event: &DetectionEvent) -> bool {
    event.objects.iter().any(|o| o.counts()) && wanted(hook, WebhookEvent::Objects, event)
}

/// Whether `hook` wants the clip of `event`: a messaging webhook with
/// `clip`, called for its detections (motion or objects), and the event
/// passes its filters.
fn wants_clip(hook: &WebhookConfig, event: &DetectionEvent) -> bool {
    hook.clip
        && gets_messages(hook)
        && (wants_objects(hook, event) || wanted(hook, WebhookEvent::Motion, event))
}

/// Whether the video of an event is the only message `hook` gets about it
/// (`clip_only`); not without the detections, which bring the videos.
fn video_only(hook: &WebhookConfig) -> bool {
    hook.clip
        && hook.clip_only
        && gets_messages(hook)
        && [WebhookEvent::Motion, WebhookEvent::Objects]
            .iter()
            .any(|k| hook.events.contains(k))
}

/// Variables of the message of a clip: those of its event, at its start.
fn clip_vars(w: &Words, event: &DetectionEvent, camera_name: &str) -> Vars {
    let mut vars = event_vars(w, event, camera_name);
    vars.retain(|(name, _)| !matches!(*name, "heure" | "date"));
    vars.extend(when_vars(w, event.start_ms));
    vars
}

/// The default message of a clip (a Discord message, rendered for ntfy and
/// Telegram), from its variables.
fn clip_discord(w: &Words, vars: &[(&'static str, String)]) -> Value {
    let var = |name: &str| {
        vars.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    };
    let mut text = w.fill("notifications.clipText", &[("time", var("heure"))]);
    let duration = var("duree");
    if !duration.is_empty() {
        text.push_str(" · ");
        text.push_str(&w.fill("notifications.clipEvent", &[("duration", duration)]));
    }
    json!({
        "username": "RustNVR",
        "embeds": [{
            "title": format!("🎬 {} · {}", var("objet"), var("camera")),
            "description": text,
            "color": 0x3B_82_F6,
        }],
    })
}

/// The video of `event` for `hook`, with the message chosen for it.
fn clip_request(
    w: &Words,
    hook: &WebhookConfig,
    event: &DetectionEvent,
    camera_name: &str,
    mp4: Bytes,
    alert: Option<Body>,
) -> Body {
    let vars = clip_vars(w, event, camera_name);
    let (payload, mut delivery) =
        customized(hook, WebhookEvent::Clip, clip_discord(w, &vars), &vars);
    if !hook.messages.contains_key(&WebhookEvent::Clip) {
        // Nothing chosen for the video: as quiet as the messages before it.
        delivery.silent = hook
            .messages
            .get(&WebhookEvent::Objects)
            .or_else(|| hook.messages.get(&WebhookEvent::Motion))
            .is_some_and(|m| m.silent);
    }
    Body::Clip {
        payload,
        mp4,
        delivery,
        alert: alert.map(Box::new),
    }
}

/// The message about `event` for a `hook` that only gets videos, when this
/// one cannot be made or sent: the one it would have had at the start.
fn alert_request(
    w: &Words,
    hook: &WebhookConfig,
    event: &DetectionEvent,
    camera_name: &str,
    jpeg: Option<&Bytes>,
) -> Body {
    let started = DetectionEvent {
        end_ms: None,
        ..event.clone()
    };
    let kind = if wants_objects(hook, event) {
        "objects"
    } else {
        "motion"
    };
    let jpeg = jpeg.filter(|_| hook.image);
    request(w, hook, kind, &started, camera_name, jpeg)
}

/// Makes the clip of `event` (once its recordings are finished) and hands
/// it to the webhooks that want it; without it, those that only get videos
/// (`clip_only`) get the message about the event.
async fn send_clip(
    shared: Arc<Shared>,
    w: Arc<Words>,
    event: DetectionEvent,
    camera_name: String,
    hooks: Vec<WebhookConfig>,
    out: mpsc::Sender<(WebhookConfig, Body)>,
) {
    let mp4 = match super::clips::event_clip(&shared, &event).await {
        Ok(mp4) => Some(mp4),
        Err(e) => {
            warn!(camera = %event.camera, id = event.id, error = %e, "event clip not made");
            None
        }
    };
    let jpeg = if hooks.iter().any(|h| video_only(h) && h.image) {
        // The boxes are drawn only for a message that surely goes.
        let kind = if mp4.is_none() {
            WebhookEvent::Objects
        } else {
            WebhookEvent::Motion
        };
        picture(&shared, kind, &event).await.map(Bytes::from)
    } else {
        None
    };
    for hook in hooks {
        let alert = video_only(&hook)
            .then(|| alert_request(&w, &hook, &event, &camera_name, jpeg.as_ref()));
        let body = match (&mp4, alert) {
            (Some(mp4), alert) => clip_request(&w, &hook, &event, &camera_name, mp4.clone(), alert),
            (None, Some(alert)) => alert,
            (None, None) => continue,
        };
        if out.send((hook, body)).await.is_err() {
            return;
        }
    }
}

/// Calls `hook` once with a sample event, for the « Essayer » button.
pub(super) async fn test(shared: &Shared, hook: &WebhookConfig) -> WebhookTestResult {
    let w = words(shared, shared.general().language).await;
    let name = w.get("notifications.testTitle");
    let sample = DetectionEvent {
        id: 0,
        camera: rustnvr_core::CameraId::new("test").expect("valid identifier"),
        kind: rustnvr_core::EventKind::Motion,
        start_ms: jiff::Timestamp::now().as_millisecond(),
        end_ms: None,
        score: 0.5,
        zones: Vec::new(),
        has_thumbnail: false,
        objects: Vec::new(),
        journey: None,
        description: None,
        person: None,
        person_score: None,
    };
    let started = Instant::now();
    let body = request(&w, hook, "test", &sample, &name, None);
    let result = match client() {
        Ok(client) => post(&client, hook, &body).await,
        Err(e) => Err(e),
    };
    let ms = started.elapsed().as_millis() as u64;
    info!(webhook = %hook.name, host = hook.host(), ok = result.is_ok(), ms, "webhook tried");
    match result {
        Ok(status) => WebhookTestResult {
            status: Some(status),
            ms,
            error: None,
        },
        Err(e) => WebhookTestResult {
            status: e.status,
            ms,
            error: Some(e.message),
        },
    }
}

/// Stores and applies the webhooks.
pub(super) fn set(shared: &Shared, hooks: Vec<WebhookConfig>) -> Result<(), ControlError> {
    let path = shared.managed_webhooks_file.clone().ok_or_else(|| {
        ControlError::Internal("no configuration file to store settings next to".into())
    })?;
    save(&path, &hooks)
        .map_err(|e| ControlError::Internal(format!("cannot write {}: {e}", path.display())))?;
    info!(
        webhooks = hooks.len(),
        enabled = hooks.iter().filter(|h| h.enabled).count(),
        "webhooks changed"
    );
    *shared.webhooks.write().unwrap_or_else(|e| e.into_inner()) = hooks;
    Ok(())
}

const HEADER: &str = "# Webhooks saisis dans l'interface web de RustNVR (fichier géré\n\
# automatiquement ; les adresses peuvent contenir un jeton, gardez-le privé).\n\
# Ils remplacent les sections [[webhooks]] de config.toml.\n\n";

#[derive(Serialize)]
struct StoredFile<'a> {
    webhooks: &'a [WebhookConfig],
}

/// Writes `hooks` to `path`, atomically, readable by its owner only.
fn save(path: &Path, hooks: &[WebhookConfig]) -> io::Result<()> {
    let body = toml::to_string(&StoredFile { webhooks: hooks }).map_err(io::Error::other)?;
    let body = rustnvr_core::sealed::seal_current(body).map_err(io::Error::other)?;
    let tmp = path.with_file_name(format!("{MANAGED_WEBHOOKS_FILE}.tmp"));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(HEADER.as_bytes())?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Reads at most `max` bytes of `response`. The flag is true when the body
/// was longer and has been cut: a server cannot make us hold an endless reply.
pub(crate) async fn read_capped(
    mut response: reqwest::Response,
    max: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let room = max - body.len();
        if chunk.len() > room {
            body.extend_from_slice(&chunk[..room]);
            return Ok((body, true));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::config::Config;
    use rustnvr_core::{CameraId, DetectedObject, EventKind};

    fn fr() -> Words {
        Words::load(None, None)
    }

    /// The client of the webhooks, as they use it.
    fn client() -> reqwest::Client {
        super::client().expect("client")
    }

    fn en() -> Words {
        Words::load(Some("en"), None)
    }

    fn hook() -> WebhookConfig {
        WebhookConfig {
            name: "n8n".into(),
            url: "http://127.0.0.1:9/hook".into(),
            kind: None,
            token: None,
            chat_id: None,
            enabled: true,
            cameras: Vec::new(),
            objects: Vec::new(),
            events: vec![
                WebhookEvent::Motion,
                WebhookEvent::Objects,
                WebhookEvent::End,
            ],
            image: true,
            messages: Default::default(),
            cooldown_minutes: 0,
            schedule: Vec::new(),
            clip: false,
            clip_only: false,
            journeys: false,
        }
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        // The server a redirect leads to: it must never be called.
        let other = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let origin = format!("http://{}", other.local_addr().expect("addr"));
        let body = Body::Json(json!({ "type": "test" }));
        for status in ["301 Moved", "302 Found", "303 See Other", "307 T", "308 P"] {
            let (url, server) = one_request(
                &format!("{status}\r\nLocation: {origin}/internal?key=k3y"),
                r#"{"message": "moved to k3y"}"#,
            )
            .await;
            let hook = WebhookConfig { url, ..hook() };
            let failure = post(&client(), &hook, &body)
                .await
                .expect_err("a redirect is a failure");
            server.await.expect("server");
            let code: u16 = status[..3].parse().expect("code");
            assert_eq!(failure.status, Some(code));
            let text = failure.message;
            assert!(text.starts_with(&format!("réponse {code} : ")), "{text}");
            assert!(text.contains("redirige"), "{text}");
            assert!(text.contains("adresse finale"), "{text}");
            // Where it leads: the server, not the rest of the address.
            assert!(text.contains(&format!("({origin})")), "{text}");
            assert!(!text.contains("internal"), "{text}");
            assert!(!text.contains("k3y"), "{text}");
            assert!(!text.contains("token"), "{text}");
        }
        let called = tokio::time::timeout(Duration::from_millis(300), other.accept()).await;
        assert!(called.is_err(), "the other server was called");
    }

    #[tokio::test]
    async fn redirects_without_a_usable_address_are_said_too() {
        let body = Body::Json(json!({ "type": "test" }));
        let long = format!("Location: https://{}.example/", "a".repeat(400));
        for location in [
            "X-None: 1",
            "Location: /elsewhere/k3y",
            "Location: file:///k3y",
            "Location: http://[k3y",
            long.as_str(),
        ] {
            let (url, server) = one_request(&format!("307 T\r\n{location}"), "").await;
            let hook = WebhookConfig { url, ..hook() };
            let failure = post(&client(), &hook, &body).await.expect_err(location);
            server.await.expect("server");
            assert_eq!(
                failure.message,
                "réponse 307 : ce webhook redirige vers une autre adresse, que RustNVR ne suit pas ; indiquez l'adresse finale du webhook (souvent https:// au lieu de http://)",
                "{location}"
            );
        }
        // A user name and password in the address are left out.
        let (url, server) = one_request("308 P\r\nLocation: https://u:k3y@nvr.example/x", "").await;
        let hook = WebhookConfig { url, ..hook() };
        let failure = post(&client(), &hook, &body).await.expect_err("redirect");
        server.await.expect("server");
        assert!(
            failure.message.contains("(https://nvr.example)"),
            "{}",
            failure.message
        );
    }

    #[tokio::test]
    async fn direct_answers_are_reported() {
        let body = Body::Json(json!({ "type": "test" }));
        let (url, server) = one_request("200 OK", "{}").await;
        let hook = WebhookConfig { url, ..hook() };
        assert_eq!(post(&client(), &hook, &body).await.expect("sent"), 200);
        server.await.expect("server");

        // Its text, shortened.
        let (url, server) = one_request("500 Oops", &format!("broken {}", "x".repeat(9000))).await;
        let hook = WebhookConfig { url, ..hook };
        let failure = post(&client(), &hook, &body).await.expect_err("500");
        server.abort();
        assert_eq!(failure.status, Some(500));
        let text = failure.message;
        assert!(text.starts_with("réponse 500 : broken xxx"), "{text}");
        assert!(text.chars().count() <= REASON_CHARS + 20, "{text}");
    }

    fn event(camera: &str, labels: &[&str]) -> DetectionEvent {
        DetectionEvent {
            id: 1,
            camera: CameraId::new(camera).expect("id"),
            kind: EventKind::Motion,
            start_ms: 1,
            end_ms: None,
            score: 0.3,
            zones: Vec::new(),
            has_thumbnail: true,
            objects: labels
                .iter()
                .map(|l| DetectedObject {
                    label: (*l).into(),
                    score: 0.9,
                    bbox: None,
                    zone: None,
                    plate: None,
                    plate_owner: None,
                    by_camera: false,
                    parked: false,
                })
                .collect(),
            journey: None,
            description: None,
            person: None,
            person_score: None,
        }
    }

    #[test]
    fn the_description_goes_with_the_picture_sent_to_the_model() {
        let mut e = event("sonnette", &["person"]);
        e.description = Some("Une personne dépose un colis.".into());
        let picture = Bytes::from_static(b"\xff\xd8seen");
        let described = WebhookConfig {
            events: vec![WebhookEvent::Description],
            objects: vec!["person".into()],
            ..hook()
        };
        assert!(wanted(&described, WebhookEvent::Description, &e));
        assert!(
            !wanted(&hook(), WebhookEvent::Description, &e),
            "not asked for"
        );
        assert!(!wanted(
            &described,
            WebhookEvent::Description,
            &event("sonnette", &["dog"])
        ));
        let Body::Json(v) = request(
            &fr(),
            &described,
            "description",
            &e,
            "Sonnette",
            Some(&picture),
        ) else {
            panic!("JSON expected");
        };
        assert_eq!(v["type"], "description");
        assert_eq!(v["event"]["description"], "Une personne dépose un colis.");
        assert_eq!(v["image"], "data:image/jpeg;base64,/9hzZWVu");
        let discord = WebhookConfig {
            url: "https://discord.com/api/webhooks/1/abc".into(),
            ..described
        };
        let Body::Message { payload, jpeg, .. } = request(
            &fr(),
            &discord,
            "description",
            &e,
            "Sonnette",
            Some(&picture),
        ) else {
            panic!("message expected");
        };
        assert_eq!(payload["embeds"][0]["title"], "Description · Sonnette");
        assert!(
            payload["embeds"][0]["description"]
                .as_str()
                .is_some_and(|d| d.contains("*Une personne dépose un colis.*"))
        );
        assert_eq!(jpeg, Some(picture));
    }

    #[test]
    fn calls_are_summed_up_for_the_log() {
        let json = Body::Json(json!({ "type": "picture", "camera": "garage" }));
        assert_eq!(json.summary(), ("json", "picture".to_owned()));
        let message = Body::Message {
            payload: json!({ "embeds": [{ "title": "Personne · Salon\nsecond" }] }),
            jpeg: Some(Bytes::from_static(b"jpeg")),
            delivery: Delivery::default(),
        };
        assert_eq!(
            message.summary(),
            ("message with picture", "Personne · Salon".to_owned())
        );
        let clip = Body::Clip {
            payload: json!({ "content": "Vidéo de 21:34" }),
            mp4: Bytes::from_static(b"mp4"),
            delivery: Delivery::default(),
            alert: None,
        };
        assert_eq!(clip.summary(), ("video", "Vidéo de 21:34".to_owned()));
    }

    #[test]
    fn journeys_are_summed_up_once() {
        use rustnvr_core::journey::{JourneyLink, JourneySettings};
        let arrows = JourneySettings {
            links: vec![JourneyLink {
                from: "sonnette".into(),
                to: "entree".into(),
                max_delay_s: 30,
                both_ways: true,
            }],
        };
        let at = |id: i64, camera: &str, start_ms: i64| DetectionEvent {
            id,
            start_ms,
            end_ms: Some(start_ms + 3_000),
            ..event(camera, &["person"])
        };
        let mut trips = Trips::default();
        let now = Instant::now();
        let held = |e: DetectionEvent| Held {
            due: now,
            event: e,
            camera_name: "Sonnette".into(),
            hooks: vec![hook()],
        };
        // Someone at the door, then at the entrance: the entrance is silent,
        // the clip of the door gives way to the journey video.
        trips.event(&at(1, "sonnette", 1_000), &arrows, 2_000);
        trips.hold(held(at(1, "sonnette", 1_000)));
        trips.event(&at(2, "entree", 9_000), &arrows, 10_000);
        assert!(!trips.follower(1) && trips.follower(2));
        assert!(trips.due(now).is_empty());
        // Someone at the door who goes away: its clip goes, once due.
        trips.event(&at(3, "sonnette", 100_000), &arrows, 101_000);
        trips.hold(Held {
            due: now + Duration::from_secs(60),
            ..held(at(3, "sonnette", 100_000))
        });
        assert!(trips.due(now).is_empty(), "not yet");
        let due = trips.due(now + Duration::from_secs(61));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].event.id, 3);

        // The journey ends: one message.
        let ended = trips.close(&arrows, 200_000);
        assert_eq!(ended.len(), 1);
        let trip = &ended[0];
        let grouping = WebhookConfig {
            journeys: true,
            ..hook()
        };
        let both = ["sonnette", "entree"];
        assert!(wants_journey(&grouping, trip, &both));
        assert!(!wants_journey(&hook(), trip, &both), "only when chosen");
        let only_cars = WebhookConfig {
            objects: vec!["car".into()],
            ..grouping.clone()
        };
        assert!(!wants_journey(&only_cars, trip, &both));
        // The door muted (someone at home): the entrance still tells, even
        // though the journey started at the door.
        assert!(wants_journey(&grouping, trip, &["entree"]));
        let door_only = WebhookConfig {
            cameras: vec!["sonnette".into()],
            ..grouping.clone()
        };
        assert!(!wants_journey(&door_only, trip, &["entree"]));
        assert!(!wants_journey(&grouping, trip, &[]), "all muted");
        let names = vec!["Sonnette".to_owned(), "Entrée".to_owned()];
        let message = journey_discord(&fr(), trip, &names);
        let text = message["embeds"][0]["description"]
            .as_str()
            .unwrap_or_default();
        assert!(text.starts_with("Sonnette → Entrée\n"), "{text}");
        assert!(text.contains("arrivée"), "{text}");
        assert!(
            message["embeds"][0]["title"]
                .as_str()
                .is_some_and(|t| t.contains("Personne")),
            "{message}"
        );
        let json = journey_body(trip, &names);
        assert_eq!(json["type"], "journey");
        assert_eq!(json["journey"]["cameras"][1]["camera_name"], "Entrée");
    }

    #[test]
    fn clips_go_as_videos_to_messaging_webhooks() {
        let ended = DetectionEvent {
            end_ms: Some(9_001),
            ..event("jardin", &["person"])
        };
        let telegram = WebhookConfig {
            url: String::new(),
            kind: Some(WebhookKind::Telegram),
            token: Some("123:AAH-secret".into()),
            chat_id: Some("42".into()),
            clip: true,
            ..hook()
        };
        assert!(wants_clip(&telegram, &ended));
        let off = WebhookConfig {
            clip: false,
            ..telegram.clone()
        };
        assert!(!wants_clip(&off, &ended));
        // RustNVR's JSON gets no video.
        let json = WebhookConfig {
            clip: true,
            ..hook()
        };
        assert!(!wants_clip(&json, &ended));
        // Only for the events the webhook is called for.
        let cars = WebhookConfig {
            objects: vec!["car".into()],
            ..telegram.clone()
        };
        assert!(!wants_clip(&cars, &ended));

        let payload = clip_discord(&fr(), &clip_vars(&fr(), &ended, "Jardin"));
        let title = payload["embeds"][0]["title"].as_str().expect("title");
        assert!(title.contains("Personne · Jardin"), "{title}");
        let mp4 = Bytes::from_static(b"mp4");
        let video =
            telegram_video_request(&client(), &telegram, &payload, &mp4, Delivery::default())
                .expect("request")
                .build()
                .expect("build");
        assert!(video.url().as_str().ends_with("/sendVideo"));
        let ntfy = WebhookConfig {
            url: "https://ntfy.sh/maison".into(),
            kind: Some(WebhookKind::Ntfy),
            ..hook()
        };
        let r = ntfy_request(
            &client(),
            &ntfy,
            &payload,
            Some((&mp4, CLIP_FILE)),
            Delivery::default(),
        )
        .expect("request")
        .build()
        .expect("build");
        assert!(
            r.url()
                .query()
                .unwrap_or_default()
                .contains("filename=evenement.mp4")
        );
    }

    #[test]
    fn messages_follow_the_language_of_rustnvr() {
        let mut e = event("garden", &["person", "car", "truck", "dog", "vehicle"]);
        e.objects[1].parked = true;
        e.objects[2].plate = Some("AB123CD".into());
        e.objects[4].by_camera = true;
        e.zones = vec!["Path".into()];
        let title = |v: &Value| v["embeds"][0]["title"].as_str().unwrap_or("").to_owned();
        let text = |v: &Value| {
            v["embeds"][0]["description"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        };
        let d = discord_payload(&en(), "objects", &e, "Garden", false);
        assert_eq!(title(&d), "Person · Garden");
        assert_eq!(
            text(&d),
            "Person 90% · Car (parked) · Truck 90% (AB123CD) · Dog 90% · Vehicle (camera)\nZones: Path"
        );
        let mut empty = event("garden", &[]);
        assert_eq!(
            title(&discord_payload(&en(), "motion", &empty, "Garden", false)),
            "Motion · Garden"
        );
        empty.kind = EventKind::Manual;
        assert_eq!(
            title(&discord_payload(&fr(), "motion", &empty, "Jardin", false)),
            "Événement manuel · Jardin"
        );
        let d = storage_discord(
            &en(),
            "NAS",
            Some("/nas est sur le disque système : le partage réseau n'est pas monté"),
            1,
        );
        assert_eq!(title(&d), "Storage degraded · NAS");
        assert_eq!(
            text(&d),
            "/nas is on the system disk: the network share is not mounted"
        );
        let offline = CameraChange::Offline {
            camera: CameraId::new("garage").expect("id"),
            error: Some("timeout".into()),
            down_for: Duration::from_secs(61),
        };
        let d = camera_discord(&en(), &offline, "Garage", 1);
        assert_eq!(title(&d), "Camera offline · Garage");
        assert_eq!(text(&d), "No picture for 1 min 01 s.\nLast error: timeout");
        let v: HashMap<_, _> = camera_vars(&en(), &offline, "Garage", 0)
            .into_iter()
            .collect();
        assert_eq!(v["etat"], "offline");
        assert!(v["date"].starts_with("19"), "{}", v["date"]);
        // No message is left with a key or a variable of its text.
        let all = [
            discord_payload(&en(), "end", &e, "Garden", false),
            discord_payload(&en(), "test", &e, "Garden", false),
            discord_payload(&en(), "description", &e, "Garden", false),
            picture_discord(&en(), "Garden", Some(PictureProblem::Frozen), 1),
            picture_discord(&en(), "Garden", Some(PictureProblem::Covered), 1),
            picture_discord(&en(), "Garden", None, 1),
            ai_discord(
                &en(),
                &AiChange::Failed {
                    error: "x".into(),
                    failures: 3,
                },
                1,
            ),
            ai_discord(
                &en(),
                &AiChange::Back {
                    failed_for: Duration::from_secs(5),
                },
                1,
            ),
            storage_discord(&en(), "NAS", None, 1),
            recording_discord(
                &en(),
                &RecordingChange::Back {
                    camera: CameraId::new("garage").expect("id"),
                    failed_for: Duration::from_secs(5),
                    errors: 2,
                },
                "Garage",
                1,
            ),
            clip_discord(&en(), &clip_vars(&en(), &e, "Garden")),
        ];
        for d in all {
            let s = d["embeds"][0].to_string();
            assert!(!s.contains("notifications."), "{s}");
            assert!(!title(&d).contains('{') && !text(&d).contains('{'), "{s}");
        }
    }

    /// A Telegram webhook sending the videos alone.
    fn videos_only() -> WebhookConfig {
        WebhookConfig {
            url: String::new(),
            kind: Some(WebhookKind::Telegram),
            token: Some("123:AAH-secret".into()),
            chat_id: Some("42".into()),
            clip: true,
            clip_only: true,
            ..hook()
        }
    }

    #[test]
    fn the_video_can_be_the_only_message() {
        assert!(video_only(&videos_only()));
        for other in [
            WebhookConfig {
                clip: false,
                ..videos_only()
            },
            WebhookConfig {
                clip_only: false,
                ..videos_only()
            },
            // RustNVR's JSON has no video.
            WebhookConfig {
                kind: Some(WebhookKind::Json),
                ..videos_only()
            },
            // No detection, so no video: the end of the events still goes.
            WebhookConfig {
                events: vec![WebhookEvent::End, WebhookEvent::Camera],
                ..videos_only()
            },
        ] {
            assert!(!video_only(&other), "{:?}", other.events);
        }
        // Called for objects only: no video of a mere motion.
        let objects = WebhookConfig {
            events: vec![WebhookEvent::Objects],
            ..videos_only()
        };
        assert!(!wants_clip(&objects, &event("jardin", &[])));
        assert!(wants_clip(&objects, &event("jardin", &["person"])));

        // Without its video, the event is told as at its start.
        let ended = DetectionEvent {
            end_ms: Some(9_001),
            ..event("jardin", &["person"])
        };
        let jpeg = Bytes::from_static(b"\xff\xd8");
        let Body::Message { payload, jpeg, .. } =
            alert_request(&fr(), &videos_only(), &ended, "Jardin", Some(&jpeg))
        else {
            panic!("a message expected");
        };
        assert_eq!(payload["embeds"][0]["title"], "Personne · Jardin");
        assert!(jpeg.is_some());
    }

    #[test]
    fn the_message_of_a_video_can_be_chosen() {
        let ended = DetectionEvent {
            end_ms: Some(9_001),
            ..event("jardin", &["person"])
        };
        let mut hook = videos_only();
        hook.messages.insert(
            WebhookEvent::Objects,
            rustnvr_core::config::WebhookMessage {
                silent: true,
                ..Default::default()
            },
        );
        let made = |hook: &WebhookConfig| {
            let mp4 = Bytes::from_static(b"mp4");
            match clip_request(&fr(), hook, &ended, "Jardin", mp4, None) {
                Body::Clip {
                    payload, delivery, ..
                } => (payload["embeds"][0].clone(), delivery),
                _ => panic!("a video expected"),
            }
        };
        let (embed, delivery) = made(&hook);
        assert_eq!(embed["title"], "🎬 Personne · Jardin");
        assert!(delivery.silent, "as the messages about objects");
        hook.messages.insert(
            WebhookEvent::Clip,
            rustnvr_core::config::WebhookMessage {
                title: Some("{objet} filmée".into()),
                text: Some("{camera}, {duree}".into()),
                priority: Some(4),
                silent: false,
            },
        );
        let (embed, delivery) = made(&hook);
        assert_eq!(embed["title"], "Personne filmée");
        assert_eq!(embed["description"], "Jardin, 9 s");
        assert_eq!(
            delivery,
            Delivery {
                priority: Some(4),
                silent: false
            }
        );
    }

    #[tokio::test]
    async fn a_video_refused_gives_way_to_its_message() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        // Refuses the videos, takes the rest.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}/maison", listener.local_addr().expect("addr"));
        let server = tokio::spawn(async move {
            let mut lines = Vec::new();
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.expect("read");
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let status = if line.contains("evenement.mp4") {
                    "413 Content Too Large"
                } else {
                    "200 OK"
                };
                let answer =
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                socket.write_all(answer.as_bytes()).await.expect("write");
                lines.push(line);
            }
            lines
        });
        let hook = WebhookConfig {
            url,
            kind: Some(WebhookKind::Ntfy),
            token: None,
            ..videos_only()
        };
        let e = event("jardin", &["person"]);
        let alert = alert_request(&fr(), &hook, &e, "Jardin", None);
        let mp4 = Bytes::from_static(b"mp4");
        let call = Call {
            body: clip_request(&fr(), &hook, &e, "Jardin", mp4, Some(alert)),
            hook,
        };
        deliver(&client(), &call, Duration::ZERO).await;
        let lines = server.await.expect("server");
        assert!(lines[0].contains("evenement.mp4") && lines[1].contains("evenement.mp4"));
        assert!(
            lines[2].starts_with("POST /maison?title=Personne+%C2%B7+Jardin")
                && !lines[2].contains("filename"),
            "{}",
            lines[2]
        );
    }

    #[test]
    fn the_schedule_follows_the_start_of_the_event() {
        let e = event("jardin", &[]);
        let (day, _) = super::super::detection::week_minute_at(e.start_ms);
        let range = |day: u8| rustnvr_core::schedule::TimeRange {
            days: vec![day],
            from: "00:00".into(),
            to: "00:00".into(),
        };
        let that_day = WebhookConfig {
            schedule: vec![range(day)],
            ..hook()
        };
        assert!(wanted(&that_day, WebhookEvent::Motion, &e));
        let other_day = WebhookConfig {
            schedule: vec![range(day % 7 + 1)],
            ..hook()
        };
        assert!(!wanted(&other_day, WebhookEvent::Motion, &e));
        assert!(!wanted(&other_day, WebhookEvent::End, &e));
        assert!(in_schedule(&hook(), e.start_ms), "no schedule: always");
    }

    #[test]
    fn ongoing_and_latest_events_are_remembered() {
        let mut sent: HashMap<i64, Sent> = (1..=600)
            .map(|id| {
                let ended = id != 7;
                (
                    id,
                    Sent {
                        ended,
                        ..Sent::default()
                    },
                )
            })
            .collect();
        forget_old(&mut sent, 601);
        assert!(sent.contains_key(&7), "still going on");
        assert!(sent.contains_key(&600) && !sent.contains_key(&100));
        assert_eq!(sent.len(), 50);
    }

    #[test]
    fn a_new_kind_of_object_is_announced_again() {
        // A long event of the garden: the dog first, the person later.
        let mut announced = Vec::new();
        let dog = event("jardin", &["dog"]);
        assert_eq!(new_kinds(&mut announced, &dog.objects), ["dog"]);
        assert!(new_kinds(&mut announced, &dog.objects).is_empty());
        let both = event("jardin", &["dog", "person"]);
        let fresh = new_kinds(&mut announced, &both.objects);
        assert_eq!(fresh, ["person"]);
        // Who gets the second call: no filter, or a filter with the person.
        assert!(wants_kinds(&hook(), &fresh));
        let persons = WebhookConfig {
            objects: vec!["person".into(), "car".into()],
            ..hook()
        };
        assert!(wants_kinds(&persons, &fresh));
        // A hook for dogs is not called again because a person joined.
        let dogs = WebhookConfig {
            objects: vec!["dog".into()],
            ..hook()
        };
        assert!(!wants_kinds(&dogs, &fresh));
    }

    #[test]
    fn filters_by_camera_object_and_kind() {
        let all = hook();
        assert!(wanted(&all, WebhookEvent::Motion, &event("jardin", &[])));
        let jardin = WebhookConfig {
            cameras: vec!["jardin".into()],
            ..hook()
        };
        assert!(!wanted(
            &jardin,
            WebhookEvent::Motion,
            &event("entree", &[])
        ));
        let persons = WebhookConfig {
            objects: vec!["person".into()],
            ..hook()
        };
        // An object filter skips plain motion, keeps the matching objects.
        assert!(!wanted(
            &persons,
            WebhookEvent::Motion,
            &event("jardin", &["person"])
        ));
        assert!(wanted(
            &persons,
            WebhookEvent::Objects,
            &event("jardin", &["person"])
        ));
        assert!(!wanted(
            &persons,
            WebhookEvent::Objects,
            &event("jardin", &["car"])
        ));
        let off = WebhookConfig {
            enabled: false,
            ..hook()
        };
        assert!(!wanted(&off, WebhookEvent::Motion, &event("jardin", &[])));
        let b = body(
            "objects",
            &event("jardin", &["person"]),
            "Jardin",
            Some(b"\xff\xd8"),
        );
        assert_eq!(b["camera_name"], "Jardin");
        assert_eq!(b["event"]["objects"][0]["label"], "person");
        assert_eq!(b["image"], "data:image/jpeg;base64,/9g=");
        // The clip call: only if ticked, with the objects filter.
        assert!(!wanted(&all, WebhookEvent::Clip, &event("jardin", &[])));
        let clips = WebhookConfig {
            events: vec![WebhookEvent::Clip],
            objects: vec!["person".into()],
            ..hook()
        };
        assert!(wanted(
            &clips,
            WebhookEvent::Clip,
            &event("jardin", &["person"])
        ));
        assert!(!wanted(
            &clips,
            WebhookEvent::Clip,
            &event("jardin", &["car"])
        ));
        let c = clip_body(
            &event("jardin", &["person"]),
            "Jardin",
            "http://nvr:8080/api/v1/clips/ab.mp4",
            99,
        );
        assert_eq!(c["type"], "clip");
        assert_eq!(c["clip_url"], "http://nvr:8080/api/v1/clips/ab.mp4");
        assert_eq!(c["clip_bytes"], 99);
        assert!(c.get("image").is_none());
        // The time-lapse call: only if ticked, for its cameras.
        assert!(!wants_about(&all, WebhookEvent::Timelapse, "jardin"));
        let timelapses = WebhookConfig {
            events: vec![WebhookEvent::Timelapse],
            cameras: vec!["jardin".into()],
            ..hook()
        };
        assert!(wants_about(&timelapses, WebhookEvent::Timelapse, "jardin"));
        assert!(!wants_about(&timelapses, WebhookEvent::Timelapse, "garage"));
        let t = timelapse_body(
            &rustnvr_core::TimelapseReady {
                camera: CameraId::new("jardin").expect("id"),
                rule: "nuit".into(),
                rule_name: "Nuit".into(),
                video: "2026-12".into(),
                path: "/api/v1/cameras/jardin/timelapse-rules/nuit/2026-12".into(),
                url: Some("http://nvr:8080/api/v1/clips/cd.mp4".into()),
                bytes: 5,
            },
            "Jardin",
        );
        assert_eq!(t["type"], "timelapse");
        assert_eq!(t["video"], "2026-12");
        assert_eq!(t["url"], "http://nvr:8080/api/v1/clips/cd.mp4");
    }

    #[test]
    fn object_recognition_is_reported_after_three_failures_then_back() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let failing = |failures| rustnvr_ai::AiHealth {
            failures,
            error: Some("provider unreachable: connection refused".into()),
            failing_since: Some(at(10)),
            last_ok: Some(start),
        };
        let mut w = AiWatch::default();
        assert_eq!(w.check(Some(&failing(2)), at(20)), None);
        assert_eq!(
            w.check(Some(&failing(3)), at(30)),
            Some(AiChange::Failed {
                error: "provider unreachable: connection refused".into(),
                failures: 3,
            })
        );
        assert_eq!(w.check(Some(&failing(9)), at(60)), None, "reported once");
        // Replaced by new settings, not tried yet: not back.
        let fresh = rustnvr_ai::AiHealth::default();
        assert_eq!(w.check(Some(&fresh), at(70)), None);
        let ok = rustnvr_ai::AiHealth {
            last_ok: Some(at(130)),
            ..Default::default()
        };
        let back = w.check(Some(&ok), at(130));
        assert_eq!(
            back,
            Some(AiChange::Back {
                failed_for: Duration::from_secs(120)
            })
        );
        assert_eq!(w.check(Some(&ok), at(140)), None);
        // Switched off while failing: nothing.
        w.check(Some(&failing(3)), at(200));
        assert_eq!(w.check(None, at(210)), None);
        assert_eq!(w.check(Some(&ok), at(220)), None);

        let failed = AiChange::Failed {
            error: "no answer within 5s".into(),
            failures: 3,
        };
        let d = ai_discord(&fr(), &failed, 1);
        assert_eq!(d["embeds"][0]["title"], "IA en panne");
        assert!(
            d["embeds"][0]["description"]
                .as_str()
                .is_some_and(|s| s.contains("3 fois de suite : no answer within 5s"))
        );
        let j = ai_body(&failed, 1);
        assert_eq!(
            (j["type"].as_str(), j["ai"]["ok"].as_bool()),
            (Some("ai"), Some(false))
        );
        let back = back.expect("back");
        let v: HashMap<_, _> = ai_vars(&fr(), &back, 0).into_iter().collect();
        assert_eq!(v["etat"], "rétablie");
        assert_eq!(v["duree"], "2 min 00 s");
        assert_eq!(ai_body(&back, 1)["ai"]["failed_ms"], 120_000);
    }

    #[test]
    fn frozen_and_covered_pictures_are_camera_calls() {
        let cam = CameraId::new("garage").expect("id");
        let d = picture_discord(&fr(), "Garage", Some(PictureProblem::Frozen), 1);
        assert_eq!(d["embeds"][0]["title"], "Image figée · Garage");
        let d = picture_discord(&fr(), "Garage", Some(PictureProblem::Covered), 1);
        assert_eq!(d["embeds"][0]["title"], "Image masquée · Garage");
        let d = picture_discord(&fr(), "Garage", None, 1);
        assert_eq!(d["embeds"][0]["title"], "Image rétablie · Garage");
        let j = picture_body(&cam, "Garage", Some(PictureProblem::Covered), 5);
        assert_eq!(j["type"], "picture");
        assert_eq!(j["picture"]["problem"], "covered");
        assert_eq!(j["picture"]["ok"], false);
        assert_eq!(picture_body(&cam, "Garage", None, 5)["picture"]["ok"], true);
        // The custom message of « camera » calls reads right.
        let v = picture_vars(&fr(), "Garage", Some(PictureProblem::Frozen), 0);
        assert_eq!(
            render("Caméra {etat} · {camera}", &v),
            "Caméra figée · Garage"
        );
    }

    #[test]
    fn cameras_are_reported_offline_after_a_minute_then_back() {
        use std::time::Duration;
        let cam = CameraId::new("garage").expect("id");
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let streaming = StreamState::Streaming {
            session: 1,
            codec: rustnvr_core::VideoCodec::H264,
            width: 1920,
            height: 1080,
            audio: None,
            since: std::time::SystemTime::now(),
        };
        let retrying = StreamState::Retrying {
            attempt: 1,
            retry_in: Duration::from_secs(2),
            error: "DESCRIBE failed".into(),
        };
        let mut a = Availability::default();
        assert_eq!(a.state(&cam, &streaming, at(0)), None);
        // A short reconnection: nothing.
        assert_eq!(a.state(&cam, &retrying, at(10)), None);
        assert!(a.due(at(40)).is_empty());
        assert_eq!(
            a.state(&cam, &streaming, at(45)),
            None,
            "back before a minute"
        );
        // Down for good: reported once, after a minute.
        a.state(&cam, &retrying, at(100));
        a.state(&cam, &StreamState::Connecting { attempt: 2 }, at(120));
        assert!(a.due(at(150)).is_empty());
        let due = a.due(at(161));
        assert_eq!(
            due,
            [CameraChange::Offline {
                camera: cam.clone(),
                error: Some("DESCRIBE failed".into()),
                down_for: Duration::from_secs(61),
            }]
        );
        assert!(a.due(at(300)).is_empty(), "reported once");
        // Back: announced with the time it was down.
        assert_eq!(
            a.state(&cam, &streaming, at(400)),
            Some(CameraChange::Online {
                camera: cam.clone(),
                down_for: Duration::from_secs(300),
            })
        );
        assert_eq!(a.state(&cam, &streaming, at(401)), None);
        // A camera that never connects at startup is reported too; a stopped
        // one (disabled, shutdown) never.
        let other = CameraId::new("jardin").expect("id");
        a.state(&other, &StreamState::Idle, at(500));
        assert_eq!(a.due(at(561)).len(), 1);
        a.state(&cam, &retrying, at(600));
        a.state(&cam, &StreamState::Stopped, at(601));
        assert!(a.due(at(700)).is_empty());

        // Calls: camera filter, messages.
        let hook = WebhookConfig {
            events: vec![WebhookEvent::Camera],
            cameras: vec!["garage".into()],
            ..hook()
        };
        assert!(wants_camera(&hook, "garage") && !wants_camera(&hook, "jardin"));
        let offline = &due[0];
        let d = camera_discord(&fr(), offline, "Garage", 1);
        assert_eq!(d["embeds"][0]["title"], "Caméra hors ligne · Garage");
        assert!(
            d["embeds"][0]["description"]
                .as_str()
                .is_some_and(|s| s.contains("1 min 01 s") && s.contains("DESCRIBE failed"))
        );
        let back = CameraChange::Online {
            camera: cam,
            down_for: Duration::from_secs(300),
        };
        assert_eq!(
            camera_discord(&fr(), &back, "Garage", 1)["embeds"][0]["title"],
            "Caméra rétablie · Garage"
        );
        let j = camera_body(offline, "Garage", 1);
        assert_eq!(j["type"], "camera");
        assert_eq!(j["camera_state"]["online"], false);
        assert_eq!(j["camera_state"]["offline_ms"], 61_000);
    }

    #[test]
    fn recording_failures_are_announced_once_then_their_end() {
        let jardin = CameraId::new("jardin").expect("id");
        let garage = CameraId::new("garage").expect("id");
        let t0 = Instant::now();
        let mut f = Failures::default();
        assert_eq!(f.segment(&jardin, t0), None, "nothing failed");
        let first = f.error(&jardin, "No space left on device", t0);
        assert_eq!(
            first,
            Some(RecordingChange::Failed {
                camera: jardin.clone(),
                error: "No space left on device".into()
            })
        );
        // The retries of the recorder are not announced again.
        assert_eq!(f.error(&jardin, "No space left on device", t0), None);
        assert_eq!(f.error(&jardin, "No space left on device", t0), None);
        assert_eq!(f.segment(&garage, t0), None, "another camera");
        let back = f.segment(&jardin, t0 + Duration::from_secs(90));
        assert_eq!(
            back,
            Some(RecordingChange::Back {
                camera: jardin.clone(),
                failed_for: Duration::from_secs(90),
                errors: 3
            })
        );
        assert_eq!(f.segment(&jardin, t0), None, "announced once");

        let hook = WebhookConfig {
            events: vec![WebhookEvent::Recording],
            cameras: vec!["jardin".into()],
            objects: vec!["person".into()],
            ..hook()
        };
        assert!(
            wants_about(&hook, WebhookEvent::Recording, "jardin"),
            "objects ignored"
        );
        assert!(!wants_about(&hook, WebhookEvent::Recording, "garage"));
        assert!(
            !wants_about(&self::hook(), WebhookEvent::Recording, "jardin"),
            "not chosen"
        );

        let j = recording_body(first.as_ref().expect("failed"), "Jardin", 5);
        assert_eq!(j["type"], "recording");
        assert_eq!(j["recording"]["ok"], false);
        assert_eq!(j["recording"]["error"], "No space left on device");
        let j = recording_body(back.as_ref().expect("back"), "Jardin", 5);
        assert_eq!(
            (
                &j["recording"]["ok"],
                &j["recording"]["errors"],
                &j["recording"]["failed_ms"]
            ),
            (&json!(true), &json!(3), &json!(90_000))
        );
        let d = recording_discord(&fr(), first.as_ref().expect("failed"), "Jardin", 5);
        assert_eq!(d["embeds"][0]["title"], "Erreur d'enregistrement · Jardin");
        let d = recording_discord(&fr(), back.as_ref().expect("back"), "Jardin", 5);
        assert_eq!(d["embeds"][0]["title"], "Enregistrement rétabli · Jardin");
        assert!(
            d["embeds"][0]["description"]
                .as_str()
                .is_some_and(|s| s.contains("3 échecs")),
            "{d}"
        );
    }

    #[test]
    fn crossing_and_storage_calls() {
        let crossings = WebhookConfig {
            events: vec![WebhookEvent::Crossing],
            ..hook()
        };
        assert!(wants_crossing(&crossings, "jardin", None));
        assert!(!wants_crossing(&hook(), "jardin", None), "not chosen");
        let persons = WebhookConfig {
            objects: vec!["person".into()],
            cameras: vec!["jardin".into()],
            ..crossings.clone()
        };
        assert!(wants_crossing(&persons, "jardin", Some("person")));
        assert!(
            !wants_crossing(&persons, "jardin", None),
            "unchecked crossing"
        );
        assert!(!wants_crossing(&persons, "jardin", Some("car")));
        assert!(!wants_crossing(&persons, "entree", Some("person")));
        let call = CrossingCall {
            camera: "jardin",
            camera_name: "Jardin",
            line: "Portail",
            forward: true,
            at_ms: 1_700_000_000_000,
            today: 3,
            object: Some("person"),
        };
        let d = crossing_discord(&fr(), &call, true);
        assert_eq!(d["embeds"][0]["title"], "Personne · Portail · Jardin");
        assert!(
            d["embeds"][0]["description"]
                .as_str()
                .is_some_and(|s| s.contains("3 passages"))
        );
        assert_eq!(d["attachments"][0]["filename"], DISCORD_PICTURE);
        let j = crossing_body(&call, None);
        assert_eq!(j["type"], "crossing");
        assert_eq!(j["crossing"]["object"], "person");
        assert_eq!(j["crossing"]["direction"], "forward");
        let lost = storage_discord(&fr(), "NAS", Some("/nas n'est pas monté"), 1);
        assert_eq!(lost["embeds"][0]["title"], "Stockage dégradé · NAS");
        assert!(lost.get("attachments").is_none());
        let back = storage_body("nas", "NAS", None, 1);
        assert_eq!(back["storage"]["available"], true);
    }

    #[test]
    fn discord_messages() {
        let discord = WebhookConfig {
            url: "https://discord.com/api/webhooks/1/token".into(),
            ..hook()
        };
        let mut e = event("jardin", &["person", "car"]);
        e.zones = vec!["Allée".into()];
        let jpeg = Bytes::from_static(b"\xff\xd8");
        let Body::Message {
            payload,
            jpeg: sent,
            ..
        } = request(&fr(), &discord, "objects", &e, "Jardin", Some(&jpeg))
        else {
            panic!("Discord address: Discord message expected");
        };
        assert_eq!(sent.as_deref(), Some(&b"\xff\xd8"[..]));
        let embed = &payload["embeds"][0];
        assert_eq!(embed["title"], "Personne · Jardin");
        assert_eq!(
            embed["description"],
            "Personne 90 % · Voiture 90 %\nZones : Allée"
        );
        assert_eq!(embed["image"]["url"], "attachment://evenement.jpg");
        assert_eq!(payload["attachments"][0]["filename"], "evenement.jpg");
        assert_eq!(embed["timestamp"], "1970-01-01T00:00:00.001Z");
        // Without picture: no attachment announced.
        let Body::Message {
            payload,
            jpeg: None,
            ..
        } = request(&fr(), &discord, "motion", &e, "Jardin", None)
        else {
            panic!("Discord message without picture expected");
        };
        assert!(payload.get("attachments").is_none());
        assert_eq!(payload["embeds"][0]["title"], "Mouvement · Jardin");
        e.end_ms = Some(125_001);
        let end = discord_payload(&fr(), "end", &e, "Jardin", false);
        assert!(
            end["embeds"][0]["description"]
                .as_str()
                .is_some_and(|d| d.ends_with("Durée : 2 min 05 s"))
        );
        // Any other address keeps RustNVR's JSON.
        assert!(matches!(
            request(&fr(), &hook(), "motion", &e, "Jardin", None),
            Body::Json(_)
        ));
    }

    #[test]
    fn quotes_the_reason_of_error_answers() {
        assert_eq!(
            reason(
                r#"{"message": "Cannot send an empty message", "code": 50006}"#,
                ""
            )
            .as_deref(),
            Some("Cannot send an empty message")
        );
        assert_eq!(reason("  bad\n token ", "").as_deref(), Some("bad token"));
        assert_eq!(reason("", ""), None);
        assert_eq!(reason("<html><body>Bad Request</body></html>", ""), None);
        // ntfy's error answers.
        assert_eq!(reason(r#"{"error": "x"}"#, "").as_deref(), Some("x"));
        assert_eq!(reason(r#"{"code": 1}"#, ""), None);
        let long = reason(&"é".repeat(500), "").expect("reason");
        assert_eq!(long.chars().count(), REASON_CHARS + 1);
        assert_eq!(duration_text(44_600), "45 s");
        assert_eq!(duration_text(3_725_000), "1 h 02 min");
    }

    /// Serves one request on a local port, answers `answer`; the request.
    async fn one_request(status: &str, json: &str) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
            json.len()
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!(
            "http://{}/api/webhooks/1/token",
            listener.local_addr().expect("addr")
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = socket.read(&mut buf).await.expect("read");
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            socket.write_all(answer.as_bytes()).await.expect("write");
            request
        });
        (url, server)
    }

    #[tokio::test]
    async fn posts_discord_messages_with_the_picture_attached() {
        let (url, server) = one_request(
            "400 Bad Request",
            r#"{"message": "Cannot send an empty message", "code": 50006}"#,
        )
        .await;
        let hook = WebhookConfig { url, ..hook() };
        let body = Body::Message {
            payload: discord_payload(&fr(), "motion", &event("jardin", &[]), "Jardin", true),
            jpeg: Some(Bytes::from_static(b"\xff\xd8JPEG")),
            delivery: Delivery::default(),
        };
        let failure = post(&client(), &hook, &body)
            .await
            .expect_err("400 answered");
        assert_eq!(failure.status, Some(400));
        assert_eq!(
            failure.message,
            "réponse 400 : Cannot send an empty message"
        );
        let request = String::from_utf8_lossy(&server.await.expect("server")).into_owned();
        assert!(request.contains("multipart/form-data; boundary="));
        assert!(request.contains("name=\"payload_json\""));
        assert!(request.contains("\"title\":\"Mouvement · Jardin\""));
        assert!(request.contains("name=\"files[0]\"; filename=\"evenement.jpg\""));
        assert!(request.contains("Content-Type: image/jpeg"));
        assert!(request.contains("JPEG"));
    }

    #[tokio::test]
    async fn posts_ntfy_notifications_with_the_picture_attached() {
        let (url, server) = one_request("200 OK", r#"{"id": "x"}"#).await;
        let hook = WebhookConfig {
            url: url.replace("/api/webhooks/1/token", "/jardin-a1b2"),
            kind: Some(WebhookKind::Ntfy),
            token: Some("tk_secret".into()),
            ..hook()
        };
        let body = request(
            &fr(),
            &hook,
            "objects",
            &event("jardin", &["person"]),
            "Jardin",
            Some(&Bytes::from_static(b"\xff\xd8JPEG")),
        );
        assert_eq!(post(&client(), &hook, &body).await.expect("sent"), 200);
        let request = String::from_utf8_lossy(&server.await.expect("server")).into_owned();
        let first = request.lines().next().unwrap_or_default();
        assert!(
            first.starts_with("POST /jardin-a1b2?title=Personne+%C2%B7+Jardin"),
            "{first}"
        );
        assert!(first.contains("&filename=evenement.jpg"), "{first}");
        assert!(first.contains("&message=Personne+90+%25"), "{first}");
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer tk_secret"),
            "{request}"
        );
        assert!(request.ends_with("JPEG"), "the picture is the body");

        // A failure: tagged, high priority, the text as the body.
        let (url, server) = one_request(
            "403 Forbidden",
            r#"{"code": 40301, "http": 403, "error": "forbidden"}"#,
        )
        .await;
        let hook = WebhookConfig {
            url,
            token: None,
            ..hook
        };
        let lost = Body::Message {
            payload: storage_discord(&fr(), "NAS", Some("/nas n'est pas monté"), 1),
            jpeg: None,
            delivery: Delivery::default(),
        };
        let failure = post(&client(), &hook, &lost).await.expect_err("refused");
        assert_eq!(failure.message, "réponse 403 : forbidden");
        let request = String::from_utf8_lossy(&server.await.expect("server")).into_owned();
        assert!(
            request.contains("tags=rotating_light&priority=high"),
            "{request}"
        );
        assert!(!request.to_ascii_lowercase().contains("authorization"));
        assert!(request.ends_with("/nas n'est pas monté"), "{request}");
    }

    #[test]
    fn telegram_messages_go_to_the_bot_api() {
        let hook = WebhookConfig {
            url: String::new(),
            kind: Some(WebhookKind::Telegram),
            token: Some("123:AAH-secret".into()),
            chat_id: Some("-10042".into()),
            ..hook()
        };
        let payload = discord_payload(
            &fr(),
            "objects",
            &event("jardin", &["person"]),
            "Jardin <1>",
            true,
        );
        let text = telegram_request(&client(), &hook, &payload, None, Delivery::default())
            .expect("request")
            .build()
            .expect("built");
        assert_eq!(
            text.url().as_str(),
            "https://api.telegram.org/bot123:AAH-secret/sendMessage"
        );
        let sent: Value =
            serde_json::from_slice(text.body().and_then(|b| b.as_bytes()).expect("body"))
                .expect("json");
        assert_eq!(sent["chat_id"], "-10042");
        assert_eq!(sent["parse_mode"], "HTML");
        assert!(
            sent["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("<b>Personne · Jardin &lt;1&gt;</b>\nPersonne 90 %")),
            "{sent}"
        );
        let photo = telegram_request(
            &client(),
            &hook,
            &payload,
            Some(&Bytes::from_static(b"\xff\xd8JPEG")),
            Delivery::default(),
        )
        .expect("request")
        .build()
        .expect("built");
        assert!(photo.url().as_str().ends_with("/sendPhoto"));
        assert!(
            photo
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("multipart/form-data"))
        );
        assert_eq!(hook.host(), "api.telegram.org", "logs never show the token");
        assert_eq!(
            reason(
                r#"{"ok": false, "error_code": 400, "description": "Bad Request: chat not found"}"#,
                ""
            ),
            Some("Bad Request: chat not found".into())
        );
    }

    #[test]
    fn custom_messages_replace_the_default_ones() {
        let mut hook = WebhookConfig {
            url: "https://discord.com/api/webhooks/1/token".into(),
            ..hook()
        };
        hook.messages.insert(
            WebhookEvent::Objects,
            rustnvr_core::config::WebhookMessage {
                title: Some("  {objet} devant {caméra} ".into()),
                text: Some("{objets} à {heure} ({zones}) {inconnue}".into()),
                priority: Some(5),
                silent: true,
            },
        );
        let mut e = event("jardin", &["person"]);
        e.zones = vec!["Allée".into()];
        let Body::Message {
            payload, delivery, ..
        } = request(&fr(), &hook, "objects", &e, "Jardin", None)
        else {
            panic!("a message expected");
        };
        let embed = &payload["embeds"][0];
        assert_eq!(embed["title"], "Personne devant Jardin");
        let text = embed["description"].as_str().unwrap_or_default();
        assert!(
            text.starts_with("Personne 90 % à ") && text.ends_with(" (Allée) {inconnue}"),
            "{text}"
        );
        assert_eq!(
            delivery,
            Delivery {
                priority: Some(5),
                silent: true
            }
        );
        // Kinds without a chosen message keep the default one.
        let Body::Message {
            payload, delivery, ..
        } = request(&fr(), &hook, "motion", &e, "Jardin", None)
        else {
            panic!("a message expected");
        };
        assert_eq!(payload["embeds"][0]["title"], "Mouvement · Jardin");
        assert_eq!(delivery, Delivery::default());

        // The variables of the other calls.
        let vars = |v: Vars| v.into_iter().collect::<HashMap<_, _>>();
        let offline = CameraChange::Offline {
            camera: CameraId::new("garage").expect("id"),
            error: Some("délai dépassé".into()),
            down_for: Duration::from_secs(75),
        };
        let v = vars(camera_vars(&fr(), &offline, "Garage", 0));
        assert_eq!(
            (
                v["etat"].as_str(),
                v["erreur"].as_str(),
                v["duree"].as_str()
            ),
            ("hors ligne", "délai dépassé", "1 min 15 s")
        );
        let v = vars(storage_vars(&fr(), "NAS", None, 0));
        assert_eq!(
            (v["stockage"].as_str(), v["etat"].as_str()),
            ("NAS", "rétabli")
        );
        let back = RecordingChange::Back {
            camera: CameraId::new("garage").expect("id"),
            failed_for: Duration::from_secs(30),
            errors: 4,
        };
        assert_eq!(
            vars(recording_vars(&fr(), &back, "Garage", 0))["echecs"],
            "4"
        );
        assert_eq!(
            render(
                "{durée} {échecs}",
                &[("duree", "1 s".into()), ("echecs", "2".into())]
            ),
            "1 s 2"
        );
        assert!(vars(when_vars(&fr(), 0))["date"].contains("1970"));
    }

    #[test]
    fn at_most_one_event_per_camera_within_the_wait() {
        let hook = WebhookConfig {
            cooldown_minutes: 10,
            ..hook()
        };
        let t0 = Instant::now();
        let later = |s| t0 + Duration::from_secs(s);
        let mut c = Cooldowns::default();
        let first = event("jardin", &[]);
        let mut second = event("jardin", &[]);
        second.id = 2;
        let mut other = event("garage", &[]);
        other.id = 3;
        assert!(c.event(&hook, &first, t0));
        assert!(
            c.event(&hook, &first, later(300)),
            "every call of the first event"
        );
        assert!(
            !c.event(&hook, &second, later(60)),
            "another event within 10 min"
        );
        assert!(
            !c.event(&hook, &second, later(700)),
            "decided once for the event"
        );
        assert!(c.event(&hook, &other, later(60)), "another camera");
        let mut third = event("jardin", &[]);
        third.id = 4;
        assert!(c.event(&hook, &third, later(601)), "after the wait");
        // Crossings are counted apart from events.
        assert!(c.crossing(&hook, "jardin", later(602)));
        assert!(!c.crossing(&hook, "jardin", later(900)));
        // Without a wait, everything goes.
        let free = self::hook();
        assert!(c.event(&free, &second, later(1)) && c.crossing(&free, "jardin", later(1)));
    }

    #[test]
    fn ntfy_and_telegram_follow_the_delivery_chosen() {
        let ntfy = WebhookConfig {
            url: "https://ntfy.sh/maison".into(),
            kind: Some(WebhookKind::Ntfy),
            ..hook()
        };
        let lost = storage_discord(&fr(), "NAS", Some("absent"), 1);
        let quiet = Delivery {
            priority: Some(2),
            silent: false,
        };
        let r = ntfy_request(&client(), &ntfy, &lost, None, quiet)
            .expect("request")
            .build()
            .expect("built");
        assert!(
            r.url().as_str().ends_with("tags=rotating_light&priority=2"),
            "{}",
            r.url()
        );
        let r = ntfy_request(&client(), &ntfy, &lost, None, Delivery::default())
            .expect("request")
            .build()
            .expect("built");
        assert!(r.url().as_str().ends_with("priority=high"), "{}", r.url());
        let telegram = WebhookConfig {
            url: String::new(),
            kind: Some(WebhookKind::Telegram),
            token: Some("123:AAH-secret".into()),
            chat_id: Some("42".into()),
            ..hook()
        };
        let silent = Delivery {
            priority: None,
            silent: true,
        };
        let r = telegram_request(&client(), &telegram, &lost, None, silent)
            .expect("request")
            .build()
            .expect("built");
        let sent: Value =
            serde_json::from_slice(r.body().and_then(|b| b.as_bytes()).expect("body"))
                .expect("json");
        assert_eq!(sent["disable_notification"], true);
    }

    #[test]
    fn a_reason_never_repeats_the_address() {
        let n8n = r#"{"message": "The requested webhook \"POST 7f3a-c0de\" is not registered."}"#;
        assert_eq!(
            reason(n8n, "https://n8n.local/webhook/7f3a-c0de").as_deref(),
            Some("The requested webhook \"POST •••\" is not registered.")
        );
        let url = "https://admin:hunter2@nvr.local/hook?token=s3cret&k=s3cret-2";
        assert_eq!(
            hide_address("nvr.local: /hook?token=s3cret&k=s3cret-2, hunter2", url),
            "nvr.local: /hook?token=•••&k=•••, •••"
        );
        // Hidden before the reason is cut.
        let long = format!("{} s3cret-topic", "x".repeat(REASON_CHARS - 5));
        let short = reason(&long, "https://ntfy.sh/s3cret-topic").expect("reason");
        assert!(!short.contains("s3c"), "{short}");
        assert_eq!(hide_address("unchanged", ""), "unchanged");
    }

    #[test]
    fn saved_webhooks_load_back() {
        let dir = tempfile::tempdir().expect("tmp");
        let config_path = dir.path().join("config.toml");
        std::fs::write(&config_path, "").expect("config");
        let hooks = vec![hook()];
        let path = dir.path().join(MANAGED_WEBHOOKS_FILE);
        save(&path, &hooks).expect("save");
        // No key in these tests: written in clear (with one, see
        // tests/sealed_webhooks.rs).
        let stored = std::fs::read_to_string(&path).expect("read");
        assert!(stored.contains(&hooks[0].url), "{stored}");
        let loaded = Config::load_with_env(&config_path, |_| None).expect("load");
        assert_eq!(loaded.webhooks, hooks);
    }

    #[test]
    fn face_json_names_a_known_person_and_flags_an_unknown_one() {
        let known = FaceCall {
            camera: "garage",
            camera_name: "Garage",
            person: Some("Julie"),
            event_id: 42,
            score: 0.87,
            at_ms: 1_700_000_000_000,
        };
        let body = face_body(&known);
        assert_eq!(body["type"], "face");
        assert_eq!(body["camera"], "garage");
        assert_eq!(body["face"]["person"], "Julie");
        assert_eq!(body["face"]["unknown"], false);
        assert_eq!(body["face"]["event_id"], 42);

        let unknown = FaceCall {
            person: None,
            ..known
        };
        let body = face_body(&unknown);
        assert_eq!(body["face"]["person"], Value::Null);
        assert_eq!(body["face"]["unknown"], true);
    }

    #[test]
    fn face_discord_titles_the_person_or_an_unknown_face() {
        let base = FaceCall {
            camera: "garage",
            camera_name: "Garage",
            person: Some("Julie"),
            event_id: 42,
            score: 0.87,
            at_ms: 1_700_000_000_000,
        };
        let known = face_discord(&en(), &base);
        assert_eq!(known["embeds"][0]["title"], "👤 Julie · Garage");

        let unknown = face_discord(
            &en(),
            &FaceCall {
                person: None,
                ..base
            },
        );
        assert_eq!(unknown["embeds"][0]["title"], "👤 Unknown face · Garage");
    }
}
