<div align="center">

<img src="web/public/favicon.svg" width="112" height="112" alt="RustNVR logo: a camera lens with a copper ring">

# RustNVR

**A light network video recorder for IP cameras, written in Rust.**<br>
H.264 / H.265 recorded **without decoding or re-encoding**, Home Assistant over MQTT, everything set in the browser.

[![Version](https://img.shields.io/github/v/release/Guiyomee/RustNVR?style=flat&label=version)](https://github.com/Guiyomee/RustNVR/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Guiyomee/RustNVR/total?style=flat&label=downloads)](https://github.com/Guiyomee/RustNVR/releases)
[![Stars](https://img.shields.io/github/stars/Guiyomee/RustNVR?style=flat&logo=github)](https://github.com/Guiyomee/RustNVR/stargazers)
[![License](https://img.shields.io/badge/license-PolyForm%20Noncommercial-orange?style=flat)](#license)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?style=flat&logo=discord&logoColor=white)](https://discord.gg/6aDKTM6pXY)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-a%20coffee-FF5E5B?style=flat&logo=kofi&logoColor=white)](https://ko-fi.com/Q4Z62AA835)

**[▶ Online demo](https://guiyomee.github.io/RustNVR/)** · **[Install](#install)** · **[Wiki](https://github.com/Guiyomee/RustNVR/wiki)** · **[Discord](https://discord.gg/6aDKTM6pXY)**

**English** · [Français](README.fr.md)

</div>

<p align="center">
  <img src="docs/images/demo-overview.jpg" width="100%" alt="Overview: cameras, recent events, storage">
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/images/demo-events.jpg" alt="Events with their thumbnails"></td>
    <td width="50%"><img src="docs/images/demo-camera.jpg" alt="Camera page, Live tab"></td>
  </tr>
  <tr>
    <td align="center"><sub>Events, with what the AI recognized</sub></td>
    <td align="center"><sub>A camera: live view, recordings, detection</sub></td>
  </tr>
</table>

<p align="center"><sub>Screenshots of the <a href="https://guiyomee.github.io/RustNVR/">online demo</a>: fictional cameras and events, nothing to install.</sub></p>

## Why RustNVR

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🪶 Light</h3>
      A single program; video is never decoded to be recorded. Next to Frigate on the same machine with the same cameras: <b>13× less memory, 2.7× less CPU</b> (<a href="#next-to-frigate">below</a>).
    </td>
    <td width="50%" valign="top">
      <h3>🖱️ Everything in the interface</h3>
      Cameras (network discovery, connection test with a live preview), storage, detection, AI, MQTT, accounts, backups (recordings, pictures and settings to a share, S3, another RustNVR or an online service through rclone — Google Drive, OneDrive… set up in the interface, sign-in included — encrypted, instant or scheduled; received backups watched read-only; restore of the settings, database, recordings and pictures from the interface, backups checked regularly). No configuration file to edit day to day.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>💾 Your disks</h3>
      Local disk, NAS (SMB, NFS), S3 or SFTP, chosen per camera, with retention per destination and a fallback to the local disk while the NAS is away.
    </td>
    <td valign="top">
      <h3>🏠 Home Assistant</h3>
      Over MQTT, with no integration to install: motion, recognized objects, status, recording, last picture, PTZ. The whole interface in Home Assistant's side panel, or RustNVR running inside Home Assistant OS (<a href="https://github.com/Guiyomee/RustNVR-HomeAssistant">apps</a>).
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>🔁 One connection to the camera</h3>
      RustNVR can republish its streams over RTSP, without converting them, for Home Assistant, Frigate or VLC.
    </td>
    <td valign="top">
      <h3>📦 Wherever you like</h3>
      Docker, a Proxmox LXC container in one command, a service on Debian / Ubuntu, an app of Home Assistant OS (beta); x86-64 and ARM 64-bit (Raspberry Pi 4 and 5).
    </td>
  </tr>
</table>

## Install

### 🐳 Docker

Image `ghcr.io/guiyomee/rustnvr`, Linux x86-64 and ARM 64-bit:

```sh
mkdir rustnvr && cd rustnvr
curl -fsSLO https://raw.githubusercontent.com/Guiyomee/RustNVR/main/compose.yaml
echo 'RUSTNVR_WEB_PASSWORD=a-strong-password' > .env && chmod 600 .env
docker compose up -d
```

### 🧱 Proxmox VE

An LXC container, from the host's shell; a menu offers every setting:

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/Guiyomee/RustNVR/main/packaging/proxmox/rustnvr-lxc.sh)"
```

### 🐧 Debian / Ubuntu

A systemd service:

```sh
sudo apt install curl ffmpeg
curl -fsSLO https://raw.githubusercontent.com/Guiyomee/RustNVR/main/packaging/install.sh
sudo bash install.sh
```

Then open `https://<server>:8080/`, account `admin`. The interface is in English, French, Danish and Brazilian Portuguese; other languages can be added with a translation file ([how to translate](web/src/locales/README.md)).

> **Full guide** in the **[wiki](https://github.com/Guiyomee/RustNVR/wiki)**, in English and French:
> [Docker](https://github.com/Guiyomee/RustNVR/wiki/EN-Docker) ·
> [Proxmox](https://github.com/Guiyomee/RustNVR/wiki/EN-Proxmox) ·
> [Debian / Ubuntu](https://github.com/Guiyomee/RustNVR/wiki/EN-Debian)

## Features

| | |
|---|---|
| 🎥 **Recording** | Continuous or motion-triggered (with the seconds before), H.264 and H.265, AAC and G.711 sound; safe writes and automatic repair after a power cut |
| 📺 **Viewing** | Control center: every camera live with its own sound and a digital zoom, one click for a large view with PTZ, talk and its events; live view in the browser (≈ 0.5 s behind), video wall, playback with a timeline and several cameras in sync, MP4 exports |
| 🧠 **Detection** | Motion with zones; optional object recognition: built-in YOLOX on the processor, an Intel graphics chip or a Google Coral, or DeepStack / CodeProject.AI; stricter at night if you wish |
| 🕹️ **Cameras** | PTZ (ONVIF), USB webcams, conversions on the graphics card (VAAPI, NVENC) for browsers without H.265 |
| 🔐 **Administration** | Administrator / viewer accounts, built-in HTTPS, webhooks, REST API, new version check |

Detailed list, with what is verified and what is not yet (in French): [docs/FONCTIONNALITES.md](docs/FONCTIONNALITES.md).

## Next to Frigate

Same Debian virtual machine, same real cameras, 4 cameras online on each side; recording, motion detection and object recognition enabled everywhere (RustNVR: built-in YOLOX-s). Measured with `docker stats` (100 % = one core):

| | Memory | CPU |
|---|---:|---:|
| **RustNVR** | **162 MiB** | **16 %** |
| Frigate | 2.17 GiB | 45 % |
| | *13× less* | *2.7× less* |

This is a snapshot: RustNVR's AI only works during motion, and a 24-hour average is still to be done. Frigate also does more: object tracking frame by frame, NVIDIA cards for its own AI, faces. RustNVR aims at reliable, frugal recording.

## Known limits

<details>
<summary>What RustNVR does not do (yet), or does with limits</summary>

- **Sound**: AAC and G.711 (converted to Opus); others (G.726, G.722…) are recorded without sound. Opus sound plays in current browsers (Safari 17 and later); not checked over HLS on iPhone. In the WebRTC live view, only the sound of G.711 cameras (as Opus), not AAC.
- **B-frames / non-monotonic timestamps**: the segment is cut (no reordering).
- **Linux only**: x86-64 and ARM 64-bit; no Windows or macOS.
- **`rtsps://`** not supported (limit of the RTSP client).
- **Camera search behind a recorder (NVR)**: only channel 1 is found; set the other cameras by hand (`channel=2`, `3`… in the address).
- **Malformed video packets** (fragments without their start, as on a Reolink E1): skipped, the picture stays damaged until the next key frame. On a camera that also does not mark the end of its frames (RTP marker bit), the RTSP client fails on the next packet: the session is restarted.
- **Retention** per storage destination and per camera (age, size). The SQLite index of recordings is rebuilt from the files (at startup, then every 10 min): a file copied by hand shows up with that delay.
- **Motion detection**: needs FFmpeg; an event lasts ≈ 1 s after an object leaves (the background adapts again); an object that stops moving is no longer detected after ≈ 1 s; shadows, foliage and rain can trigger it: tune the sensitivity and the zones (since 2026.12.01: « Ignore small specks » and « Only when the AI recognizes an object » per camera). An event running during a hard stop is closed at its start time.
- **Remote storage**: NAS (written directly); S3 and SFTP by uploading finished segments (a minute behind with 60 s segments), without playback from the remote side nor retention there (use the bucket's lifecycle rules, or a clean-up on the SFTP server). The segment being written when the NAS fails is recovered a few minutes after it returns.
- **WebRTC live view**: prototype, no STUN/TURN: it needs a direct UDP path between the browser and the server (local network or VPN); an H.265 camera goes through the H.264 conversion (FFmpeg). Tested in Edge only.
- **Interface**: H.265 live and playback are converted to H.264 when the browser does not decode H.265 (FFmpeg; a few seconds of wait per file played, picture reduced to 1280 px wide); on iPhone the live view needs iOS 17.1 or later (Managed Media Source; untested on a real iPhone, as is HLS playback there); network (address, HTTPS) and the cameras of config.toml are only changed in `config.toml`. A gap between two segments (reconnection, motion recording) stays visible: the player jumps to the next block. A converted H.265 live view sometimes falls back from the Intel graphics chip to the processor when it starts (it still works, with more CPU).
- **Memory**: the AI on the Intel graphics chip adds ≈ 350 MB to RustNVR; with it, give a container at least 2 GB.

</details>

## Documentation

📖 **[Wiki: install and user guide](https://github.com/Guiyomee/RustNVR/wiki)**, in English and French: cameras, storage, detection, notifications, Home Assistant, accounts, troubleshooting.

Reference, in French:
[MQTT](docs/MQTT.md) ·
[AI](docs/AI.md) ·
[Features](docs/FONCTIONNALITES.md) ·
[Development](docs/DEVELOPPEMENT.md) ·
[Changelog](CHANGELOG.md) ·
[Architecture](ARCHITECTURE.md) ·
[Interface](FRONTEND.md) ·
[API](API_CONTRACT.md) ·
[Technical choices](docs/adr/0001-choix-techniques-fondamentaux.md)

## Development

🤖 RustNVR is developed with the help of [Claude](https://claude.com) (Anthropic), which writes a good part of the code. The choices and the tests on real cameras are made by the maintainer.

## Support

💬 Feedback, a camera that does not work, an idea: open an [issue](https://github.com/Guiyomee/RustNVR/issues) or ask on [Discord](https://discord.gg/6aDKTM6pXY), in English or French.

☕ If RustNVR is useful to you:

<a href="https://ko-fi.com/Q4Z62AA835"><img height="36" src="https://storage.ko-fi.com/cdn/kofi6.png?v=6" alt="Buy Me a Coffee at ko-fi.com"></a>

## License

RustNVR is **source-available** under the [PolyForm Noncommercial License 1.0.0](LICENSE), since version 2026.11.10:

- ✅ **free for any non-commercial use**: at home, in a homelab, for an association, education or research; you may read, change and share it, keeping the `Required Notice` line of [LICENSE](LICENSE);
- ✉️ **any commercial use needs the author's written permission**: selling it or a modified version, offering it as a paid service, using it in a company or inside a product. Ask on [Discord](https://discord.gg/6aDKTM6pXY) or in an [issue](https://github.com/Guiyomee/RustNVR/issues).

<details>
<summary>Earlier versions, bundled libraries, contributions</summary>

Versions up to 2026.11.09 were published under MIT or Apache 2.0 ([LICENSE-MIT](licenses/LICENSE-MIT), [LICENSE-APACHE](licenses/LICENSE-APACHE)) and stay under them; the contributions received under those licenses are included under their terms. The name « RustNVR » and its logo are not covered by any of these licenses.

The compiled program contains libopus (Xiph.Org and others, 3-clause BSD license: [LICENSE-libopus](LICENSE-libopus)); the release archives also ship ONNX Runtime (Microsoft, MIT license), TensorFlow Lite (Apache-2.0) and libedgetpu (Apache-2.0) with their notices.

By submitting a contribution, you agree that it is distributed under the PolyForm Noncommercial License 1.0.0 and that the author may also offer it under other terms (a commercial license, for instance).

</details>
