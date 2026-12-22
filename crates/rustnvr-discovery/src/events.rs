//! ONVIF events: what the camera detects itself (motion, person, vehicle,
//! animal, doorbell press…), through its event service and a `PullPoint`
//! subscription: `GetEventProperties` lists the topics, then
//! `CreatePullPointSubscription`, `PullMessages` in a loop, `Renew` and
//! `Unsubscribe`.
//!
//! Some cameras send topics they do not list (a Reolink doorbell lists
//! motion only, and sends `RuleEngine/MyRuleDetector/PeopleDetect`…): the
//! topics of a camera are those it lists and those it sends.

use crate::onvif::{Client, OnvifError};
use crate::xml::Element;
use rustnvr_core::Secret;
use std::time::Duration;

const WSNT: &str = "http://docs.oasis-open.org/wsn/b-2";
const TEV: &str = "http://www.onvif.org/ver10/events/wsdl";

/// What a detection topic is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DetectionKind {
    /// Motion in the picture (`RuleEngine/CellMotionDetector/Motion`).
    Motion,
    /// Motion alarm of the video source (`VideoSource/MotionAlarm`).
    MotionAlarm,
    /// A person.
    Person,
    /// A vehicle.
    Vehicle,
    /// An animal.
    Animal,
    /// A face.
    Face,
    /// Someone pressed the doorbell.
    Visitor,
    /// A parcel left or taken.
    Package,
    /// Another analytics rule of the camera (line, field, tampering…).
    Other,
}

impl DetectionKind {
    /// Name used by the API and the settings (`person`).
    pub fn as_str(self) -> &'static str {
        match self {
            DetectionKind::Motion => "motion",
            DetectionKind::MotionAlarm => "motion_alarm",
            DetectionKind::Person => "person",
            DetectionKind::Vehicle => "vehicle",
            DetectionKind::Animal => "animal",
            DetectionKind::Face => "face",
            DetectionKind::Visitor => "visitor",
            DetectionKind::Package => "package",
            DetectionKind::Other => "other",
        }
    }

    /// Object label given to the events it makes (`person`), as the AI
    /// labels objects; `None` for motion, which names no object.
    pub fn object_label(self) -> Option<&'static str> {
        match self {
            DetectionKind::Motion | DetectionKind::MotionAlarm | DetectionKind::Other => None,
            other => Some(other.as_str()),
        }
    }
}

/// What `topic` (without prefixes) detects, `None` when it is not a
/// detection (configuration changed, storage failure, processor load…).
pub fn detection_kind(topic: &str) -> Option<DetectionKind> {
    let last = topic
        .rsplit('/')
        .next()
        .unwrap_or(topic)
        .to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| last.contains(w));
    if topic.eq_ignore_ascii_case("VideoSource/MotionAlarm") {
        return Some(DetectionKind::MotionAlarm);
    }
    if !topic.starts_with("RuleEngine/") {
        return None;
    }
    Some(if has(&["people", "person", "human", "body"]) {
        DetectionKind::Person
    } else if has(&["vehicle", "car"]) {
        DetectionKind::Vehicle
    } else if has(&["dogcat", "animal", "pet", "dog", "cat"]) {
        DetectionKind::Animal
    } else if has(&["face"]) {
        DetectionKind::Face
    } else if has(&["visitor", "doorbell", "ring", "call"]) {
        DetectionKind::Visitor
    } else if has(&["package", "parcel"]) {
        DetectionKind::Package
    } else if topic.starts_with("RuleEngine/CellMotionDetector") || last == "motion" {
        DetectionKind::Motion
    } else {
        DetectionKind::Other
    })
}

/// `tns1:RuleEngine/tnsaxis:VMD3/vmd` without its namespace prefixes:
/// `RuleEngine/VMD3/vmd`.
pub fn plain_topic(topic: &str) -> String {
    topic
        .trim()
        .split('/')
        .map(|part| part.rsplit(':').next().unwrap_or(part))
        .collect::<Vec<_>>()
        .join("/")
}

/// A topic the camera lists (`GetEventProperties`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topic {
    /// Without prefixes (`RuleEngine/CellMotionDetector/Motion`).
    pub name: String,
    /// Names of the values its messages carry (`IsMotion`).
    pub items: Vec<String>,
}

/// How a message relates to the state it carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operation {
    /// The state at the start of the subscription, not something that
    /// happened.
    Initialized,
    /// The state changed.
    #[default]
    Changed,
    /// The state no longer exists.
    Deleted,
}

/// A message received from the camera.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// Topic, without prefixes.
    pub topic: String,
    /// When the camera says it happened (UTC, as written by the camera).
    pub time: Option<String>,
    /// Initial state, change or removal.
    pub operation: Operation,
    /// Where (`VideoSourceConfigurationToken`, `Rule`…).
    pub source: Vec<(String, String)>,
    /// The values (`IsMotion` = `true`…).
    pub data: Vec<(String, String)>,
}

/// `true`/`1`/`on`, `false`/`0`/`off` (any case).
fn boolean(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "on" => Some(true),
        "false" | "0" | "off" => Some(false),
        _ => None,
    }
}

impl Message {
    /// The on/off state it carries: its `IsMotion`, `State`, `LogicalState`,
    /// `IsInside`, `IsTamper` or `Active` value, or its only value when that
    /// one is a boolean; `None` otherwise.
    pub fn state(&self) -> Option<bool> {
        const NAMES: [&str; 6] = [
            "ismotion",
            "state",
            "logicalstate",
            "isinside",
            "istamper",
            "active",
        ];
        self.data
            .iter()
            .find(|(name, _)| NAMES.contains(&name.to_ascii_lowercase().as_str()))
            .and_then(|(_, value)| boolean(value))
            .or_else(|| match self.data.as_slice() {
                [(_, value)] => boolean(value),
                _ => None,
            })
    }
}

/// The leaf topics of a `TopicSet`, in document order.
fn topics_of(set: &Element) -> Vec<Topic> {
    fn walk(el: &Element, path: &str, out: &mut Vec<Topic>) {
        for child in &el.children {
            if child.name == "MessageDescription" {
                continue;
            }
            let name = if path.is_empty() {
                child.name.clone()
            } else {
                format!("{path}/{}", child.name)
            };
            if child.attr("topic") == Some("true") {
                let mut items = Vec::new();
                if let Some(data) = child
                    .child("MessageDescription")
                    .and_then(|d| d.child("Data"))
                {
                    let mut found = Vec::new();
                    data.find_all("SimpleItemDescription", &mut found);
                    items = found
                        .iter()
                        .filter_map(|i| i.attr("Name").map(str::to_owned))
                        .collect();
                }
                out.push(Topic {
                    name: name.clone(),
                    items,
                });
            }
            walk(child, &name, out);
        }
    }
    let mut out = Vec::new();
    walk(set, "", &mut out);
    out
}

/// `Name`/`Value` pairs of the `SimpleItem`s under `el`.
fn items(el: Option<&Element>) -> Vec<(String, String)> {
    let Some(el) = el else {
        return Vec::new();
    };
    let mut found = Vec::new();
    el.find_all("SimpleItem", &mut found);
    found
        .into_iter()
        .filter_map(|i| Some((i.attr("Name")?.to_owned(), i.attr("Value")?.to_owned())))
        .collect()
}

/// The messages of a `PullMessagesResponse`, in order.
fn messages_of(body: &Element) -> Vec<Message> {
    let mut found = Vec::new();
    body.find_all("NotificationMessage", &mut found);
    found
        .into_iter()
        .filter_map(|n| {
            let topic = plain_topic(&n.child("Topic")?.text);
            // wsnt:Message holds the tt:Message.
            let inner = n.child("Message").and_then(|m| m.child("Message"));
            let operation = match inner.and_then(|m| m.attr("PropertyOperation")) {
                Some("Initialized") => Operation::Initialized,
                Some("Deleted") => Operation::Deleted,
                _ => Operation::Changed,
            };
            Some(Message {
                topic,
                time: inner.and_then(|m| m.attr("UtcTime")).map(str::to_owned),
                operation,
                source: items(inner.and_then(|m| m.child("Source"))),
                data: items(inner.and_then(|m| m.child("Data"))),
            })
        })
        .filter(|m| !m.topic.is_empty())
        .collect()
}

/// ISO 8601 duration of whole seconds (`PT60S`).
fn duration(d: Duration) -> String {
    format!("PT{}S", d.as_secs().max(1))
}

/// A `PullPoint` subscription on the camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscription {
    /// Address of its subscription manager, where it is pulled.
    pub address: String,
}

/// The event service of a camera.
pub struct EventService {
    client: Client,
    url: String,
}

impl EventService {
    /// Finds the event service of the camera whose device service is at
    /// `device_url` ([`OnvifError::NoEvents`] when it has none).
    pub async fn connect(
        device_url: &str,
        credentials: Option<(String, Secret)>,
        timeout: Duration,
    ) -> Result<Self, OnvifError> {
        let mut client = Client::new(credentials, timeout)?;
        client.sync_clock(device_url).await?;
        let caps = client
            .call(
                device_url,
                "<tds:GetCapabilities><tds:Category>Events</tds:Category></tds:GetCapabilities>",
                true,
            )
            .await?;
        let events = caps.find("Events").ok_or(OnvifError::NoEvents)?;
        if events.text_at(&["WSPullPointSupport"]) == Some("false") {
            return Err(OnvifError::NoEvents);
        }
        let url = events
            .text_at(&["XAddr"])
            .ok_or(OnvifError::NoEvents)?
            .to_owned();
        Ok(Self { client, url })
    }

    /// The topics the camera lists, in its order.
    pub async fn topics(&self) -> Result<Vec<Topic>, OnvifError> {
        let body = self
            .client
            .call_addressed(
                &self.url,
                &format!(r#"<tev:GetEventProperties xmlns:tev="{TEV}"/>"#),
                "http://www.onvif.org/ver10/events/wsdl/EventPortType/GetEventPropertiesRequest",
                None,
            )
            .await?;
        Ok(body.find("TopicSet").map(topics_of).unwrap_or_default())
    }

    /// Subscribes; the camera ends the subscription after `lifetime`
    /// unless it is renewed (or pulled, on some cameras).
    pub async fn subscribe(&self, lifetime: Duration) -> Result<Subscription, OnvifError> {
        let body = self
            .client
            .call_addressed(
                &self.url,
                &format!(
                    r#"<tev:CreatePullPointSubscription xmlns:tev="{TEV}"><tev:InitialTerminationTime>{}</tev:InitialTerminationTime></tev:CreatePullPointSubscription>"#,
                    duration(lifetime)
                ),
                "http://www.onvif.org/ver10/events/wsdl/EventPortType/CreatePullPointSubscriptionRequest",
                None,
            )
            .await?;
        let address = body
            .find("SubscriptionReference")
            .and_then(|r| r.text_at(&["Address"]))
            .ok_or_else(|| OnvifError::Other("abonnement ONVIF sans adresse".into()))?
            .to_owned();
        Ok(Subscription { address })
    }

    /// Messages received since the last pull: the camera answers as soon as
    /// it has some, or after `wait` with none; `limit` at most.
    pub async fn pull(
        &self,
        subscription: &Subscription,
        wait: Duration,
        limit: u32,
    ) -> Result<Vec<Message>, OnvifError> {
        let body = self
            .client
            .call_addressed(
                &subscription.address,
                &format!(
                    r#"<tev:PullMessages xmlns:tev="{TEV}"><tev:Timeout>{}</tev:Timeout><tev:MessageLimit>{}</tev:MessageLimit></tev:PullMessages>"#,
                    duration(wait),
                    limit.max(1)
                ),
                "http://www.onvif.org/ver10/events/wsdl/PullPointSubscription/PullMessagesRequest",
                Some(wait + Duration::from_secs(10)),
            )
            .await?;
        Ok(messages_of(&body))
    }

    /// Keeps the subscription for `lifetime` from now.
    pub async fn renew(
        &self,
        subscription: &Subscription,
        lifetime: Duration,
    ) -> Result<(), OnvifError> {
        self.client
            .call_addressed(
                &subscription.address,
                &format!(
                    r#"<wsnt:Renew xmlns:wsnt="{WSNT}"><wsnt:TerminationTime>{}</wsnt:TerminationTime></wsnt:Renew>"#,
                    duration(lifetime)
                ),
                "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager/RenewRequest",
                None,
            )
            .await
            .map(|_| ())
    }

    /// Ends the subscription (cameras keep few of them).
    pub async fn unsubscribe(&self, subscription: Subscription) -> Result<(), OnvifError> {
        self.client
            .call_addressed(
                &subscription.address,
                &format!(r#"<wsnt:Unsubscribe xmlns:wsnt="{WSNT}"/>"#),
                "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager/UnsubscribeRequest",
                None,
            )
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    /// The topic set of the Reolink doorbell (15/12/2026), shortened.
    const DOORBELL_TOPICS: &str = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"><s:Body><tev:GetEventPropertiesResponse xmlns:tev="http://www.onvif.org/ver10/events/wsdl" xmlns:wstop="http://docs.oasis-open.org/wsn/t-1" xmlns:tns1="http://www.onvif.org/ver10/topics" xmlns:tt="http://www.onvif.org/ver10/schema"><wstop:TopicSet><tns1:VideoSource><tns1:MotionAlarm wstop:topic="true"><tt:MessageDescription IsProperty="true"><tt:Source><tt:SimpleItemDescription Name="Source" Type="tt:ReferenceToken"/></tt:Source><tt:Data><tt:SimpleItemDescription Name="State" Type="xs:boolean"/></tt:Data></tt:MessageDescription></tns1:MotionAlarm></tns1:VideoSource><tns1:RuleEngine><tns1:CellMotionDetector><tns1:Motion wstop:topic="true"><tt:MessageDescription IsProperty="true"><tt:Data><tt:SimpleItemDescription Name="IsMotion" Type="xs:boolean"/></tt:Data></tt:MessageDescription></tns1:Motion></tns1:CellMotionDetector></tns1:RuleEngine></wstop:TopicSet></tev:GetEventPropertiesResponse></s:Body></s:Envelope>"#;

    /// Two messages as the doorbell sends them: an initial state and a
    /// change on a topic it does not list.
    const DOORBELL_MESSAGES: &str = r#"<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://www.w3.org/2003/05/soap-envelope" xmlns:wsnt="http://docs.oasis-open.org/wsn/b-2" xmlns:tt="http://www.onvif.org/ver10/schema" xmlns:tev="http://www.onvif.org/ver10/events/wsdl"><SOAP-ENV:Body><tev:PullMessagesResponse><tev:CurrentTime>2026-12-15T18:46:15Z</tev:CurrentTime><wsnt:NotificationMessage><wsnt:Topic Dialect="http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet">tns1:RuleEngine/CellMotionDetector/Motion</wsnt:Topic><wsnt:Message><tt:Message UtcTime="2026-12-15T18:46:15Z" PropertyOperation="Initialized"><tt:Source><tt:SimpleItem Name="VideoSourceConfigurationToken" Value="000"/><tt:SimpleItem Name="Rule" Value="000"/></tt:Source><tt:Data><tt:SimpleItem Name="IsMotion" Value="false"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage><wsnt:NotificationMessage><wsnt:Topic>tns1:RuleEngine/MyRuleDetector/PeopleDetect</wsnt:Topic><wsnt:Message><tt:Message UtcTime="2026-12-15T18:47:02Z" PropertyOperation="Changed"><tt:Source><tt:SimpleItem Name="Source" Value="000"/></tt:Source><tt:Data><tt:SimpleItem Name="State" Value="true"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage></tev:PullMessagesResponse></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;

    #[test]
    fn topics_lose_their_prefixes() {
        assert_eq!(
            plain_topic(" tns1:RuleEngine/CellMotionDetector/Motion "),
            "RuleEngine/CellMotionDetector/Motion"
        );
        assert_eq!(
            plain_topic("tns1:RuleEngine/tnsaxis:VMD3/vmd3_video_1"),
            "RuleEngine/VMD3/vmd3_video_1"
        );
        assert_eq!(
            plain_topic("VideoSource/MotionAlarm"),
            "VideoSource/MotionAlarm"
        );
    }

    #[test]
    fn reads_the_listed_topics_and_their_values() {
        let root = xml::parse(DOORBELL_TOPICS).expect("xml");
        let topics = topics_of(root.find("TopicSet").expect("set"));
        assert_eq!(
            topics,
            [
                Topic {
                    name: "VideoSource/MotionAlarm".into(),
                    items: vec!["State".into()],
                },
                Topic {
                    name: "RuleEngine/CellMotionDetector/Motion".into(),
                    items: vec!["IsMotion".into()],
                },
            ]
        );
    }

    #[test]
    fn reads_pulled_messages() {
        let root = xml::parse(DOORBELL_MESSAGES).expect("xml");
        let got = messages_of(root.find("Body").expect("body"));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].topic, "RuleEngine/CellMotionDetector/Motion");
        assert_eq!(got[0].operation, Operation::Initialized);
        assert_eq!(got[0].state(), Some(false));
        assert_eq!(got[0].source[1], ("Rule".to_owned(), "000".to_owned()));
        assert_eq!(got[1].topic, "RuleEngine/MyRuleDetector/PeopleDetect");
        assert_eq!(got[1].operation, Operation::Changed);
        assert_eq!(got[1].time.as_deref(), Some("2026-12-15T18:47:02Z"));
        assert_eq!(got[1].state(), Some(true));
    }

    #[test]
    fn states_are_read_from_their_usual_names() {
        let m = |data: &[(&str, &str)]| Message {
            data: data
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
            ..Message::default()
        };
        assert_eq!(m(&[("LogicalState", "1")]).state(), Some(true));
        assert_eq!(
            m(&[("Level", "3"), ("isMotion", "false")]).state(),
            Some(false)
        );
        assert_eq!(m(&[("Alarm", "ON")]).state(), Some(true));
        assert_eq!(m(&[("Level", "3")]).state(), None);
        assert_eq!(m(&[("A", "true"), ("B", "false")]).state(), None);
        assert_eq!(m(&[]).state(), None);
    }

    #[test]
    fn detections_are_told_from_other_topics() {
        use DetectionKind::*;
        for (topic, kind) in [
            ("RuleEngine/CellMotionDetector/Motion", Some(Motion)),
            ("VideoSource/MotionAlarm", Some(MotionAlarm)),
            ("RuleEngine/MyRuleDetector/PeopleDetect", Some(Person)),
            ("RuleEngine/MyRuleDetector/VehicleDetect", Some(Vehicle)),
            ("RuleEngine/MyRuleDetector/DogCatDetect", Some(Animal)),
            ("RuleEngine/MyRuleDetector/FaceDetect", Some(Face)),
            ("RuleEngine/MyRuleDetector/Visitor", Some(Visitor)),
            ("RuleEngine/MyRuleDetector/Package", Some(Package)),
            ("RuleEngine/FieldDetector/ObjectsInside", Some(Other)),
            // A group of topics, not a detection.
            ("RuleEngine", None),
            ("VideoSource/ImageTooDark/ImagingService", None),
            ("Device/HardwareFailure/StorageFailure", None),
            ("Monitoring/ProcessorUsage", None),
            ("Media/ProfileChanged", None),
        ] {
            assert_eq!(detection_kind(topic), kind, "{topic}");
        }
        assert_eq!(Person.object_label(), Some("person"));
        assert_eq!(Motion.object_label(), None);
    }

    fn soap(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope" xmlns:tds="d" xmlns:tt="s" xmlns:tev="e" xmlns:wsnt="n" xmlns:wsa="a"><env:Body>{body}</env:Body></env:Envelope>"#
        )
    }

    /// A fake camera with an event service (`events`: whether it announces
    /// one); the requests it received (headers and body).
    async fn camera(events: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let log = log.clone();
                tokio::spawn(async move {
                    let mut req = Vec::new();
                    let mut buf = [0u8; 8192];
                    loop {
                        let Ok(n) = s.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        req.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&req);
                        if let Some(end) = text.find("\r\n\r\n") {
                            let len = text[..end]
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .and_then(|v| v.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if req.len() >= end + 4 + len {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&req).into_owned();
                    log.lock().expect("log").push(text.clone());
                    let events_caps = if events {
                        format!(
                            "<tt:Events><tt:XAddr>http://{addr}/onvif/event_service</tt:XAddr><tt:WSPullPointSupport>true</tt:WSPullPointSupport></tt:Events>"
                        )
                    } else {
                        String::new()
                    };
                    let body = if text.contains("GetSystemDateAndTime") {
                        soap(
                            "<tds:GetSystemDateAndTimeResponse><tds:SystemDateAndTime><tt:UTCDateTime><tt:Time><tt:Hour>8</tt:Hour><tt:Minute>0</tt:Minute><tt:Second>0</tt:Second></tt:Time><tt:Date><tt:Year>2030</tt:Year><tt:Month>1</tt:Month><tt:Day>2</tt:Day></tt:Date></tt:UTCDateTime></tds:SystemDateAndTime></tds:GetSystemDateAndTimeResponse>",
                        )
                    } else if !text.contains("<wsse:Username>admin</wsse:Username>") {
                        soap(
                            "<env:Fault><env:Code><env:Value>env:Sender</env:Value><env:Subcode><env:Value>ter:NotAuthorized</env:Value></env:Subcode></env:Code><env:Reason><env:Text>Sender not Authorized</env:Text></env:Reason></env:Fault>",
                        )
                    } else if text.contains("GetCapabilities") {
                        soap(&format!(
                            "<tds:GetCapabilitiesResponse><tds:Capabilities>{events_caps}</tds:Capabilities></tds:GetCapabilitiesResponse>"
                        ))
                    } else if text.contains("GetEventProperties") {
                        DOORBELL_TOPICS.to_owned()
                    } else if text.contains("CreatePullPointSubscription") {
                        soap(&format!(
                            "<tev:CreatePullPointSubscriptionResponse><tev:SubscriptionReference><wsa:Address>http://{addr}/onvif/subscription?id=7&amp;x=1</wsa:Address></tev:SubscriptionReference></tev:CreatePullPointSubscriptionResponse>"
                        ))
                    } else if text.contains("PullMessages") {
                        DOORBELL_MESSAGES.to_owned()
                    } else {
                        // Renew, Unsubscribe.
                        soap("<wsnt:Response/>")
                    };
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/soap+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(answer.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}/onvif/device_service"), seen)
    }

    fn admin() -> Option<(String, Secret)> {
        Some(("admin".to_owned(), Secret::new("pw".to_owned())))
    }

    #[tokio::test]
    async fn subscribes_pulls_renews_and_unsubscribes() {
        let (url, seen) = camera(true).await;
        let service = EventService::connect(&url, admin(), Duration::from_secs(5))
            .await
            .expect("events");
        let topics = service.topics().await.expect("topics");
        assert_eq!(topics.len(), 2);
        let sub = service
            .subscribe(Duration::from_secs(60))
            .await
            .expect("subscribe");
        assert!(sub.address.ends_with("/onvif/subscription?id=7&x=1"));
        let messages = service
            .pull(&sub, Duration::from_secs(1), 50)
            .await
            .expect("pull");
        assert_eq!(messages.len(), 2);
        let address = sub.address.clone();
        service
            .renew(&sub, Duration::from_secs(60))
            .await
            .expect("renew");
        service.unsubscribe(sub).await.expect("unsubscribe");
        let log = seen.lock().expect("log").clone();
        let request = |what: &str| {
            log.iter()
                .find(|r| r.contains(what))
                .cloned()
                .unwrap_or_default()
        };
        // Each request carries its action, its address and the credentials.
        let pull = request("PullMessages>");
        assert!(pull.contains("PullPointSubscription/PullMessagesRequest</wsa:Action>"));
        assert!(pull.contains(&format!(
            "<wsa:To xmlns:wsa=\"http://www.w3.org/2005/08/addressing\">{}</wsa:To>",
            crate::xml::escape(&address)
        )));
        assert!(pull.contains("<tev:Timeout>PT1S</tev:Timeout>"));
        assert!(pull.contains("UsernameToken"));
        assert!(request("<wsnt:Renew").contains("<wsnt:TerminationTime>PT60S"));
        assert!(request("<wsnt:Unsubscribe").contains("UnsubscribeRequest</wsa:Action>"));
        assert!(
            request("CreatePullPointSubscription>").contains("<tev:InitialTerminationTime>PT60S")
        );
    }

    #[tokio::test]
    async fn a_camera_without_events_or_with_other_credentials_is_refused() {
        let (url, _) = camera(false).await;
        assert!(matches!(
            EventService::connect(&url, admin(), Duration::from_secs(5)).await,
            Err(OnvifError::NoEvents)
        ));
        let (url, _) = camera(true).await;
        let other = Some(("viewer".to_owned(), Secret::new("pw".to_owned())));
        assert!(matches!(
            EventService::connect(&url, other, Duration::from_secs(5)).await,
            Err(OnvifError::Unauthorized)
        ));
    }
}
