//! Home Assistant MQTT discovery messages.
//!
//! Each camera becomes a device with: a motion sensor, a connectivity
//! sensor, a recording sensor, a recording mode selector, switches for motion
//! detection and sound, buttons creating an event and taking a picture, and
//! camera entities showing the picture of the last event and the last picture
//! taken (with object recognition: person, vehicle and animal sensors and a
//! camera entity of the last person, boxes drawn). The NVR itself is a device with the number of
//! connected cameras, the disk usage and a switch pausing detection on every
//! camera.
//!
//! Unique identifiers derive from the MQTT client identifier and the camera
//! identifier, so they stay stable across restarts and several NVRs can
//! share a broker.

use crate::{CameraView, Topics};
use rustnvr_core::CameraId;
use serde_json::{Value, json};

/// State of the « Dernier clip » sensor: the end of the event of the clip,
/// as a UTC date (a `timestamp` sensor, shown « 12 minutes ago »).
const LAST_CLIP_TIME: &str = "{{ ((value_json.end_ms or value_json.start_ms) / 1000) | timestamp_custom('%Y-%m-%dT%H:%M:%S+00:00', false) }}";

/// `(component, object suffix)` of the entities of a camera.
const CAMERA_ENTITIES: &[(&str, &str)] = &[
    ("binary_sensor", "motion"),
    ("binary_sensor", "status"),
    ("binary_sensor", "recording"),
    ("switch", "motion_detection"),
    ("switch", "audio"),
    ("binary_sensor", "person"),
    ("sensor", "person_count"),
    ("camera", "snapshot"),
    ("camera", "person_snapshot"),
    ("select", "record_mode"),
    ("button", "create_event"),
    ("button", "take_capture"),
    ("camera", "capture"),
    ("switch", "active"),
    ("button", "reboot"),
    ("binary_sensor", "night"),
    ("switch", "notifications"),
    ("binary_sensor", "vehicle"),
    ("binary_sensor", "animal"),
    ("binary_sensor", "clip_pending"),
    ("sensor", "last_clip"),
    ("sensor", "last_timelapse"),
];

/// Discovery node identifier: the client identifier restricted to the
/// characters Home Assistant accepts.
fn node_id(client_id: &str) -> String {
    client_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn config_topic(prefix: &str, component: &str, client_id: &str, object: &str) -> String {
    format!(
        "{prefix}/{component}/{}/{object}/config",
        node_id(client_id)
    )
}

fn nvr_device(client_id: &str) -> Value {
    json!({
        "identifiers": [node_id(client_id)],
        "name": "RustNVR",
        "manufacturer": "RustNVR",
        "model": "NVR",
        "sw_version": rustnvr_core::release_version(),
    })
}

/// Discovery topics of a camera (to remove it).
pub(crate) fn camera_config_topics(prefix: &str, client_id: &str, cam: &CameraId) -> Vec<String> {
    CAMERA_ENTITIES
        .iter()
        .map(|(component, what)| {
            config_topic(prefix, component, client_id, &format!("{cam}_{what}"))
        })
        .collect()
}

/// The Home Assistant device of a camera: what it says of itself (maker,
/// model, firmware, serial number, read through ONVIF) once read, else
/// « RustNVR / Caméra ».
fn camera_device(node: &str, c: &CameraView) -> Value {
    let mut device = json!({
        "identifiers": [format!("{node}_{}", c.id)],
        "name": c.name,
        "manufacturer": "RustNVR",
        "model": "Caméra",
        "via_device": node,
    });
    if let Some(d) = &c.device {
        for (key, value) in [
            ("manufacturer", &d.manufacturer),
            ("model", &d.model),
            ("sw_version", &d.firmware),
            ("serial_number", &d.serial),
        ] {
            if let Some(v) = value {
                device[key] = v.clone().into();
            }
        }
    }
    device
}

/// Discovery messages of a camera: `(topic, JSON payload)`; `clips`: the
/// event clips are made (`[mqtt.clips]`).
pub(crate) fn camera_configs(
    prefix: &str,
    client_id: &str,
    topics: &Topics,
    c: &CameraView,
    clips: bool,
) -> Vec<(String, String)> {
    let node = node_id(client_id);
    let device = camera_device(&node, c);
    let availability = json!([{ "topic": topics.availability() }]);
    let entity = |what: &str, name: &str| {
        json!({
            "name": name,
            "unique_id": format!("{node}_{}_{what}", c.id),
            "object_id": format!("{node}_{}_{what}", c.id),
            "device": device,
            "availability": availability,
        })
    };
    let mut out = Vec::new();
    let mut push = |component: &str, what: &str, mut v: Value, extra: Value| {
        if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
            v.extend(extra.clone());
        }
        out.push((
            config_topic(prefix, component, client_id, &format!("{}_{what}", c.id)),
            // An empty payload removes the entity.
            if v.is_null() {
                String::new()
            } else {
                v.to_string()
            },
        ));
    };
    push(
        "binary_sensor",
        "motion",
        entity("motion", "Mouvement"),
        json!({
            "device_class": "motion",
            "state_topic": topics.camera(&c.id, "motion"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    push(
        "binary_sensor",
        "status",
        entity("status", "Connexion"),
        json!({
            "device_class": "connectivity",
            "entity_category": "diagnostic",
            "state_topic": topics.camera(&c.id, "status"),
            "payload_on": "online",
            "payload_off": "offline",
        }),
    );
    push(
        "binary_sensor",
        "recording",
        entity("recording", "Enregistrement continu"),
        json!({
            "icon": "mdi:record-rec",
            "state_topic": topics.camera(&c.id, "recording"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    push(
        "switch",
        "motion_detection",
        entity("motion_detection", "Détection de mouvement"),
        json!({
            "icon": "mdi:motion-sensor",
            "entity_category": "config",
            "state_topic": topics.camera(&c.id, "motion_detection"),
            "command_topic": topics.camera(&c.id, "motion_detection/set"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    push(
        "switch",
        "audio",
        entity("audio", "Enregistrement du son"),
        json!({
            "icon": "mdi:microphone",
            "entity_category": "config",
            "state_topic": topics.camera(&c.id, "audio"),
            "command_topic": topics.camera(&c.id, "audio/set"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    if c.person_detection {
        push(
            "binary_sensor",
            "person",
            entity("person", "Personne"),
            json!({
                "device_class": "occupancy",
                "icon": "mdi:account",
                "state_topic": topics.camera(&c.id, "person"),
                "payload_on": "ON",
                "payload_off": "OFF",
            }),
        );
        push(
            "sensor",
            "person_count",
            entity("person_count", "Personnes"),
            json!({
                "icon": "mdi:account-multiple",
                "state_class": "measurement",
                "state_topic": topics.camera(&c.id, "person_count"),
            }),
        );
    } else {
        // Without object recognition: remove sensors announced before.
        push("binary_sensor", "person", Value::Null, Value::Null);
        push("sensor", "person_count", Value::Null, Value::Null);
    }
    push(
        "camera",
        "snapshot",
        entity("snapshot", "Dernier mouvement"),
        json!({ "topic": topics.camera(&c.id, "snapshot") }),
    );
    if c.person_detection {
        push(
            "camera",
            "person_snapshot",
            entity("person_snapshot", "Dernière personne"),
            json!({ "topic": topics.camera(&c.id, "person/snapshot") }),
        );
    } else {
        push("camera", "person_snapshot", Value::Null, Value::Null);
    }
    push(
        "select",
        "record_mode",
        entity("record_mode", "Mode d'enregistrement"),
        json!({
            "icon": "mdi:record-rec",
            "entity_category": "config",
            "options": crate::RECORD_MODES.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "state_topic": topics.camera(&c.id, "record_mode"),
            "command_topic": topics.camera(&c.id, "record_mode/set"),
        }),
    );
    push(
        "button",
        "create_event",
        entity("create_event", "Créer un événement"),
        json!({
            "icon": "mdi:bookmark-plus",
            "command_topic": topics.camera(&c.id, "event/create"),
            "payload_press": "PRESS",
        }),
    );
    push(
        "button",
        "take_capture",
        entity("take_capture", "Prendre une capture"),
        json!({
            "icon": "mdi:camera",
            "command_topic": topics.camera(&c.id, "capture/take"),
            "payload_press": "PRESS",
        }),
    );
    push(
        "camera",
        "capture",
        entity("capture", "Capture"),
        json!({ "topic": topics.camera(&c.id, "capture") }),
    );
    // Pauses the camera until RustNVR restarts (not a configuration switch:
    // shown with the main controls).
    push(
        "switch",
        "active",
        entity("active", "Caméra active"),
        json!({
            "icon": "mdi:cctv",
            "state_topic": topics.camera(&c.id, "active"),
            "command_topic": topics.camera(&c.id, "active/set"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    // Only for a camera with an ONVIF port (removed otherwise).
    if c.onvif {
        push(
            "button",
            "reboot",
            entity("reboot", "Redémarrer la caméra"),
            json!({
                "icon": "mdi:restart",
                "device_class": "restart",
                "entity_category": "config",
                "command_topic": topics.camera(&c.id, "reboot"),
                "payload_press": "PRESS",
            }),
        );
    } else {
        push("button", "reboot", Value::Null, Value::Null);
    }
    push(
        "binary_sensor",
        "night",
        entity("night", "Vision nocturne"),
        json!({
            "icon": "mdi:weather-night",
            "state_topic": topics.camera(&c.id, "night"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    // Off: no notification of its detections, recording and events go on
    // (an automation mutes a camera while someone is home). Shown with the
    // main controls.
    push(
        "switch",
        "notifications",
        entity("notifications", "Notifications"),
        json!({
            "icon": "mdi:bell",
            "state_topic": topics.camera(&c.id, "notifications"),
            "command_topic": topics.camera(&c.id, "notifications/set"),
            "payload_on": "ON",
            "payload_off": "OFF",
        }),
    );
    // Vehicle and animal sensors, like the person one (object recognition).
    for (what, name, icon) in [
        ("vehicle", "Véhicule", "mdi:car"),
        ("animal", "Animal", "mdi:paw"),
    ] {
        if c.person_detection {
            push(
                "binary_sensor",
                what,
                entity(what, name),
                json!({
                    "device_class": "occupancy",
                    "icon": icon,
                    "state_topic": topics.camera(&c.id, what),
                    "payload_on": "ON",
                    "payload_off": "OFF",
                }),
            );
        } else {
            push("binary_sensor", what, Value::Null, Value::Null);
        }
    }
    // Event clips: being made, and the address of the last one.
    if clips {
        push(
            "binary_sensor",
            "clip_pending",
            entity("clip_pending", "Clip en cours"),
            json!({
                "icon": "mdi:movie-open-cog",
                "state_topic": topics.camera(&c.id, "clip_pending"),
                "payload_on": "ON",
                "payload_off": "OFF",
            }),
        );
        // The state is the end of the event (« 12 minutes ago », a readable
        // history); the address is the `clip_url` attribute.
        push(
            "sensor",
            "last_clip",
            entity("last_clip", "Dernier clip"),
            json!({
                "icon": "mdi:filmstrip",
                "device_class": "timestamp",
                "state_topic": topics.camera(&c.id, "clip"),
                "value_template": LAST_CLIP_TIME,
                "json_attributes_topic": topics.camera(&c.id, "clip"),
            }),
        );
    } else {
        push("binary_sensor", "clip_pending", Value::Null, Value::Null);
        push("sensor", "last_clip", Value::Null, Value::Null);
    }
    // The last time-lapse ready (daily, of a rule or on demand): its video,
    // with the rule and addresses as attributes.
    push(
        "sensor",
        "last_timelapse",
        entity("last_timelapse", "Dernier time-lapse"),
        json!({
            "icon": "mdi:timelapse",
            "state_topic": topics.camera(&c.id, "timelapse"),
            "value_template": "{{ value_json.video }}",
            "json_attributes_topic": topics.camera(&c.id, "timelapse"),
        }),
    );
    out
}

/// Discovery messages of the NVR device.
pub(crate) fn nvr_configs(prefix: &str, client_id: &str, topics: &Topics) -> Vec<(String, String)> {
    let node = node_id(client_id);
    let availability = json!([{ "topic": topics.availability() }]);
    vec![
        (
            config_topic(prefix, "switch", client_id, "detection"),
            json!({
                "name": "Détection (toutes les caméras)",
                "unique_id": format!("{node}_detection"),
                "object_id": format!("{node}_detection"),
                "icon": "mdi:motion-sensor",
                "state_topic": topics.system("detection"),
                "command_topic": topics.system("detection/set"),
                "payload_on": "ON",
                "payload_off": "OFF",
                "device": nvr_device(client_id),
                "availability": availability,
            })
            .to_string(),
        ),
        (
            config_topic(prefix, "sensor", client_id, "cameras_online"),
            json!({
                "name": "Caméras en ligne",
                "unique_id": format!("{node}_cameras_online"),
                "object_id": format!("{node}_cameras_online"),
                "icon": "mdi:cctv",
                "state_class": "measurement",
                "state_topic": topics.system("cameras_online"),
                "device": nvr_device(client_id),
                "availability": availability,
            })
            .to_string(),
        ),
        (
            config_topic(prefix, "binary_sensor", client_id, "disk_low"),
            json!({
                "name": "Espace disque faible",
                "unique_id": format!("{node}_disk_low"),
                "object_id": format!("{node}_disk_low"),
                "device_class": "problem",
                "state_topic": topics.system("disk_low"),
                "payload_on": "ON",
                "payload_off": "OFF",
                "device": nvr_device(client_id),
                "availability": availability,
            })
            .to_string(),
        ),
        (
            config_topic(prefix, "binary_sensor", client_id, "storage_problem"),
            json!({
                "name": "Stockage dégradé",
                "unique_id": format!("{node}_storage_problem"),
                "object_id": format!("{node}_storage_problem"),
                "device_class": "problem",
                "state_topic": topics.system("storage_problem"),
                "payload_on": "ON",
                "payload_off": "OFF",
                "device": nvr_device(client_id),
                "availability": availability,
            })
            .to_string(),
        ),
        (
            config_topic(prefix, "sensor", client_id, "disk_used_percent"),
            json!({
                "name": "Disque des enregistrements",
                "unique_id": format!("{node}_disk_used_percent"),
                "object_id": format!("{node}_disk_used_percent"),
                "icon": "mdi:harddisk",
                "unit_of_measurement": "%",
                "state_class": "measurement",
                "entity_category": "diagnostic",
                "state_topic": topics.system("disk_used_percent"),
                "device": nvr_device(client_id),
                "availability": availability,
            })
            .to_string(),
        ),
    ]
}

/// Discovery topics of the presence entities of line `label` (sensor and
/// reset button) of camera `cam`.
pub(crate) fn presence_config_topics(
    prefix: &str,
    client_id: &str,
    cam: &CameraId,
    label: &str,
) -> [String; 2] {
    [
        config_topic(
            prefix,
            "sensor",
            client_id,
            &format!("{cam}_line_{label}_present"),
        ),
        config_topic(
            prefix,
            "button",
            client_id,
            &format!("{cam}_line_{label}_presence_reset"),
        ),
    ]
}

/// Discovery topic of the PTZ preset selector of camera `cam`.
pub(crate) fn ptz_config_topic(prefix: &str, client_id: &str, cam: &CameraId) -> String {
    config_topic(prefix, "select", client_id, &format!("{cam}_ptz_preset"))
}

/// Discovery message of the PTZ preset selector of camera `c`: choosing a
/// name sends the camera to that position (no state: the camera may move
/// by other means).
pub(crate) fn ptz_config(
    prefix: &str,
    client_id: &str,
    topics: &Topics,
    c: &CameraView,
) -> (String, String) {
    let node = node_id(client_id);
    (
        ptz_config_topic(prefix, client_id, &c.id),
        json!({
            "name": "Position PTZ",
            "unique_id": format!("{node}_{}_ptz_preset", c.id),
            "object_id": format!("{node}_{}_ptz_preset", c.id),
            "icon": "mdi:pan",
            "options": c.ptz_presets,
            "command_topic": topics.camera(&c.id, "ptz/preset/set"),
            "optimistic": true,
            "device": camera_device(&node, c),
            "availability": [{ "topic": topics.availability() }],
        })
        .to_string(),
    )
}

/// Discovery topics of the PTZ move buttons of camera `cam`.
pub(crate) fn ptz_move_config_topics(prefix: &str, client_id: &str, cam: &CameraId) -> Vec<String> {
    crate::PtzStep::ALL
        .iter()
        .map(|(_, key, _, _)| {
            config_topic(prefix, "button", client_id, &format!("{cam}_ptz_{key}"))
        })
        .collect()
}

/// Discovery messages of the PTZ move buttons of camera `c`: each press moves
/// it a little (`<p>/<camera>/ptz/move`).
pub(crate) fn ptz_move_configs(
    prefix: &str,
    client_id: &str,
    topics: &Topics,
    c: &CameraView,
) -> Vec<(String, String)> {
    let node = node_id(client_id);
    crate::PtzStep::ALL
        .iter()
        .map(|(_, key, name, icon)| {
            (
                config_topic(prefix, "button", client_id, &format!("{}_ptz_{key}", c.id)),
                json!({
                    "name": name,
                    "unique_id": format!("{node}_{}_ptz_{key}", c.id),
                    "object_id": format!("{node}_{}_ptz_{key}", c.id),
                    "icon": icon,
                    "command_topic": topics.camera(&c.id, "ptz/move"),
                    "payload_press": key,
                    "device": camera_device(&node, c),
                    "availability": [{ "topic": topics.availability() }],
                })
                .to_string(),
            )
        })
        .collect()
}

/// Discovery messages of the presence of `line` of camera `c`: who is inside
/// (sensor) and a reset button.
pub(crate) fn presence_configs(
    prefix: &str,
    client_id: &str,
    topics: &Topics,
    c: &CameraView,
    line: &str,
) -> Vec<(String, String)> {
    let node = node_id(client_id);
    let label = crate::topic_label(line);
    let device = camera_device(&node, c);
    let availability = json!([{ "topic": topics.availability() }]);
    let [sensor, button] = presence_config_topics(prefix, client_id, &c.id, &label);
    vec![
        (
            sensor,
            json!({
                "name": format!("Présents · {line}"),
                "unique_id": format!("{node}_{}_line_{label}_present", c.id),
                "object_id": format!("{node}_{}_line_{label}_present", c.id),
                "icon": "mdi:account-group",
                "state_class": "measurement",
                "state_topic": topics.camera(&c.id, &format!("line/{label}/present")),
                "device": device,
                "availability": availability,
            })
            .to_string(),
        ),
        (
            button,
            json!({
                "name": format!("Remettre à zéro · {line}"),
                "unique_id": format!("{node}_{}_line_{label}_presence_reset", c.id),
                "object_id": format!("{node}_{}_line_{label}_presence_reset", c.id),
                "icon": "mdi:account-off",
                "entity_category": "config",
                "command_topic": topics.camera(&c.id, &format!("line/{label}/presence/reset")),
                "payload_press": "PRESS",
                "device": device,
                "availability": availability,
            })
            .to_string(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_discovery_is_stable_and_removable() {
        let topics = Topics {
            prefix: "rustnvr".into(),
        };
        let cam = CameraView {
            id: CameraId::new("jardin").expect("id"),
            name: "Jardin".into(),
            online: true,
            recording: false,
            record_mode: rustnvr_core::config::RecordMode::Continuous,
            motion_enabled: true,
            motion_active: false,
            audio_enabled: true,
            active: true,
            notifications: true,
            onvif: true,
            night: Some(true),
            device: Some(crate::DeviceView {
                manufacturer: Some("Dahua".into()),
                model: Some("IPC-HDW2431T".into()),
                firmware: Some("2.8".into()),
                serial: None,
            }),
            person_detection: true,
            presence: vec![("Porte du garage".into(), 1)],
            ptz_presets: vec!["Portail".into(), "Allée".into()],
            ptz: true,
        };
        // PTZ moves: six buttons sending their direction.
        let moves = ptz_move_configs("homeassistant", "rustnvr", &topics, &cam);
        assert_eq!(moves.len(), 6);
        assert_eq!(
            moves.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(),
            ptz_move_config_topics("homeassistant", "rustnvr", &cam.id)
        );
        assert_eq!(
            moves[0].0,
            "homeassistant/button/rustnvr/jardin_ptz_left/config"
        );
        let left: Value = serde_json::from_str(&moves[0].1).expect("json");
        assert_eq!(left["command_topic"], "rustnvr/jardin/ptz/move");
        assert_eq!(left["payload_press"], "left");
        assert_eq!(left["name"], "PTZ gauche");
        let zoom: Value = serde_json::from_str(&moves[5].1).expect("json");
        assert_eq!(zoom["payload_press"], "zoom_out");
        // PTZ presets: a selector whose options are their names.
        let (topic, payload) = ptz_config("homeassistant", "rustnvr", &topics, &cam);
        assert_eq!(
            topic,
            "homeassistant/select/rustnvr/jardin_ptz_preset/config"
        );
        assert_eq!(topic, ptz_config_topic("homeassistant", "rustnvr", &cam.id));
        let select: Value = serde_json::from_str(&payload).expect("json");
        assert_eq!(select["options"], json!(["Portail", "Allée"]));
        assert_eq!(select["command_topic"], "rustnvr/jardin/ptz/preset/set");
        let configs = camera_configs("homeassistant", "rustnvr", &topics, &cam, true);
        assert_eq!(configs.len(), CAMERA_ENTITIES.len());
        let (topic, payload) = &configs[0];
        assert_eq!(
            topic,
            "homeassistant/binary_sensor/rustnvr/jardin_motion/config"
        );
        let v: Value = serde_json::from_str(payload).expect("json");
        assert_eq!(v["unique_id"], "rustnvr_jardin_motion");
        assert_eq!(v["state_topic"], "rustnvr/jardin/motion");
        assert_eq!(v["device"]["name"], "Jardin");
        assert_eq!(v["device"]["manufacturer"], "Dahua");
        assert_eq!(v["device"]["model"], "IPC-HDW2431T");
        assert_eq!(v["device"]["sw_version"], "2.8");
        assert!(v["device"].get("serial_number").is_none(), "not given");
        assert_eq!(v["availability"][0]["topic"], "rustnvr/availability");
        let switch: Value = serde_json::from_str(&configs[3].1).expect("json");
        assert_eq!(
            switch["command_topic"],
            "rustnvr/jardin/motion_detection/set"
        );
        let audio: Value = serde_json::from_str(&configs[4].1).expect("json");
        assert_eq!(audio["command_topic"], "rustnvr/jardin/audio/set");
        // Presence of a line: a sensor and a reset button, named after the line.
        let presence =
            presence_configs("homeassistant", "rustnvr", &topics, &cam, "Porte du garage");
        assert_eq!(
            presence[0].0,
            "homeassistant/sensor/rustnvr/jardin_line_porte_du_garage_present/config"
        );
        let sensor: Value = serde_json::from_str(&presence[0].1).expect("json");
        assert_eq!(
            sensor["state_topic"],
            "rustnvr/jardin/line/porte_du_garage/present"
        );
        assert_eq!(sensor["name"], "Présents · Porte du garage");
        let button: Value = serde_json::from_str(&presence[1].1).expect("json");
        assert_eq!(
            button["command_topic"],
            "rustnvr/jardin/line/porte_du_garage/presence/reset"
        );
        assert_eq!(
            presence_config_topics("homeassistant", "rustnvr", &cam.id, "porte_du_garage")[1],
            presence[1].0
        );
        assert_eq!(audio["unique_id"], "rustnvr_jardin_audio");
        let person: Value = serde_json::from_str(&configs[5].1).expect("json");
        assert_eq!(person["state_topic"], "rustnvr/jardin/person");
        assert_eq!(person["device_class"], "occupancy");
        let count: Value = serde_json::from_str(&configs[6].1).expect("json");
        assert_eq!(count["state_topic"], "rustnvr/jardin/person_count");
        assert_eq!(count["unique_id"], "rustnvr_jardin_person_count");
        assert_eq!(count["state_class"], "measurement");
        let picture: Value = serde_json::from_str(&configs[8].1).expect("json");
        assert_eq!(picture["topic"], "rustnvr/jardin/person/snapshot");
        assert_eq!(picture["unique_id"], "rustnvr_jardin_person_snapshot");
        // Recording mode, manual event, picture on command.
        assert_eq!(
            configs[9].0,
            "homeassistant/select/rustnvr/jardin_record_mode/config"
        );
        let mode: Value = serde_json::from_str(&configs[9].1).expect("json");
        assert_eq!(
            mode["options"],
            json!(["Continu", "Sur mouvement", "Arrêté"])
        );
        assert_eq!(mode["command_topic"], "rustnvr/jardin/record_mode/set");
        let event: Value = serde_json::from_str(&configs[10].1).expect("json");
        assert_eq!(event["command_topic"], "rustnvr/jardin/event/create");
        let take: Value = serde_json::from_str(&configs[11].1).expect("json");
        assert_eq!(take["command_topic"], "rustnvr/jardin/capture/take");
        let capture: Value = serde_json::from_str(&configs[12].1).expect("json");
        assert_eq!(capture["topic"], "rustnvr/jardin/capture");
        assert_ne!(take["unique_id"], capture["unique_id"]);
        // Pause until restart.
        assert_eq!(
            configs[13].0,
            "homeassistant/switch/rustnvr/jardin_active/config"
        );
        let active: Value = serde_json::from_str(&configs[13].1).expect("json");
        assert_eq!(active["command_topic"], "rustnvr/jardin/active/set");
        assert_eq!(active["state_topic"], "rustnvr/jardin/active");
        assert_eq!(active["name"], "Caméra active");
        let reboot: Value = serde_json::from_str(&configs[14].1).expect("json");
        assert_eq!(reboot["command_topic"], "rustnvr/jardin/reboot");
        assert_eq!(reboot["device_class"], "restart");
        let night: Value = serde_json::from_str(&configs[15].1).expect("json");
        assert_eq!(night["state_topic"], "rustnvr/jardin/night");
        assert_eq!(night["name"], "Vision nocturne");
        assert_eq!(
            configs[16].0,
            "homeassistant/switch/rustnvr/jardin_notifications/config"
        );
        let notifications: Value = serde_json::from_str(&configs[16].1).expect("json");
        assert_eq!(
            notifications["command_topic"],
            "rustnvr/jardin/notifications/set"
        );
        assert_eq!(notifications["name"], "Notifications");
        let vehicle: Value = serde_json::from_str(&configs[17].1).expect("json");
        assert_eq!(vehicle["state_topic"], "rustnvr/jardin/vehicle");
        assert_eq!(vehicle["name"], "Véhicule");
        let animal: Value = serde_json::from_str(&configs[18].1).expect("json");
        assert_eq!(animal["state_topic"], "rustnvr/jardin/animal");
        assert_eq!(animal["unique_id"], "rustnvr_jardin_animal");
        let pending: Value = serde_json::from_str(&configs[19].1).expect("json");
        assert_eq!(pending["state_topic"], "rustnvr/jardin/clip_pending");
        assert_eq!(pending["name"], "Clip en cours");
        let clip: Value = serde_json::from_str(&configs[20].1).expect("json");
        assert_eq!(clip["state_topic"], "rustnvr/jardin/clip");
        assert_eq!(clip["value_template"], LAST_CLIP_TIME);
        assert_eq!(clip["device_class"], "timestamp");
        assert_eq!(clip["json_attributes_topic"], "rustnvr/jardin/clip");
        // The NVR: a switch pausing detection everywhere.
        let nvr = nvr_configs("homeassistant", "rustnvr", &topics);
        assert_eq!(nvr[0].0, "homeassistant/switch/rustnvr/detection/config");
        let detection: Value = serde_json::from_str(&nvr[0].1).expect("json");
        assert_eq!(detection["command_topic"], "rustnvr/detection/set");
        assert_eq!(detection["state_topic"], "rustnvr/detection");
        // Without object recognition, the sensor is removed (empty payload).
        let without = CameraView {
            person_detection: false,
            ..cam.clone()
        };
        let configs = camera_configs("homeassistant", "rustnvr", &topics, &without, false);
        assert_eq!(
            configs[5].0,
            "homeassistant/binary_sensor/rustnvr/jardin_person/config"
        );
        assert!(configs[5].1.is_empty());
        assert!(configs[6].1.is_empty());
        assert!(configs[8].1.is_empty());
        assert!(configs[17].1.is_empty());
        assert!(configs[18].1.is_empty());
        // Without clips, their sensors are removed.
        assert!(configs[19].1.is_empty());
        assert!(configs[20].1.is_empty());
        // Without an ONVIF port, no restart button.
        let fixed = CameraView {
            onvif: false,
            ..cam.clone()
        };
        let configs = camera_configs("homeassistant", "rustnvr", &topics, &fixed, false);
        assert!(configs[14].1.is_empty());
        // Removal targets exactly the published topics.
        let removal = camera_config_topics("homeassistant", "rustnvr", &cam.id);
        assert_eq!(
            removal,
            configs.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>()
        );
        assert_eq!(node_id("nvr salon/1"), "nvr_salon_1");
    }
}
