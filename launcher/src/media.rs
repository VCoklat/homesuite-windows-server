//! The media player's server half, only for files the browser cannot play itself (MKV with HEVC,
//! AVI, WMV, AC3/DTS sound, ...): the file is sent once, then ffmpeg streams it back as MP4 (or HLS
//! for Safari) from any point, with the sound track and subtitles asked for.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use http_body::Frame;
use http_body_util::{BodyExt, StreamBody};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdout, Command};

use crate::say;
use crate::web::*;

pub struct Media {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub dir: PathBuf,
    pub max_bytes: u64,
    /// try the graphics chip's H.264 encoder before x264 (PLAYER_ENCODER=x264 turns this off)
    pub hardware: bool,
    pub encoder: tokio::sync::OnceCell<Encoder>,
    /// what is in a file, as ffprobe told it: it does not change, and each jump in the video asks for it
    pub seen: std::sync::Mutex<std::collections::HashMap<PathBuf, serde_json::Value>>,
}

pub type Encoder = &'static [&'static str];

const X264: Encoder = &[
    "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
];

/// For a device that is away: what a line of 1 Mbit/s carries, sound included. x264 on purpose: at so few bits it looks
/// better than the graphics chip's, a picture this small costs it little, and the chip can stay asleep.
const FAR: Encoder = &[
    "-c:v", "libx264", "-preset", "veryfast", "-crf", "26", "-maxrate", "700k", "-bufsize",
    "1400k", "-pix_fmt", "yuv420p",
];

/// a list of a video that nobody asked for so long is not converted any further
const LEFT: Duration = Duration::from_secs(180);

/// NVIDIA, Intel Quick Sync, AMD: much less CPU and power than x264, when the PC has one
const HARDWARE: [Encoder; 3] = [
    &[
        "-c:v",
        "h264_nvenc",
        "-preset",
        "p4",
        "-rc",
        "vbr",
        "-cq",
        "23",
        "-b:v",
        "0",
        "-pix_fmt",
        "yuv420p",
    ],
    &[
        "-c:v",
        "h264_qsv",
        "-preset",
        "veryfast",
        "-global_quality",
        "23",
        "-pix_fmt",
        "nv12",
    ],
    &[
        "-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "22", "-qp_p", "24",
        "-pix_fmt", "yuv420p",
    ],
];

fn ffmpeg_command(exe: &PathBuf, args: &[String]) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn query(req: &Req, key: &str) -> Option<String> {
    req.uri().query()?.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| {
            percent_encoding::percent_decode_str(v)
                .decode_utf8_lossy()
                .to_string()
        })
    })
}

impl Media {
    pub fn available(&self) -> bool {
        self.ffmpeg.exists() && self.ffprobe.exists()
    }

    /// removes uploads older than 6 hours (and everything at start)
    pub fn clean(&self, all: bool) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for e in rd.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d > Duration::from_secs(6 * 3600))
                .unwrap_or(true);
            if all || old {
                let p = e.path();
                let _ = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
    }

    fn file_of(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let p = self.dir.join(format!("{id}.media"));
        p.exists().then_some(p)
    }

    pub async fn handle(&self, req: Req, ctx: &Ctx) -> Resp {
        if !self.available() {
            return text(StatusCode::NOT_IMPLEMENTED, "ffmpeg is not in bin\\");
        }
        // (?q=asli: as it is, however slow the line)
        let far = crate::line::away(ctx.remote, req.headers())
            && query(&req, "q").as_deref() != Some("asli");
        let path = req.uri().path().to_string();
        let parts: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
        match (req.method(), parts.as_slice()) {
            (&Method::GET, ["ping"]) => json("{\"ok\":true}"),
            (&Method::POST, ["upload"]) => self.upload(req).await,
            (&Method::GET, ["stream", f]) => {
                let id = f.trim_end_matches(".mp4").to_string();
                self.stream(&req, &id, far).await
            }
            (&Method::GET, ["subs", f]) => {
                let id = f.trim_end_matches(".vtt").to_string();
                self.subs(&req, &id).await
            }
            (&Method::GET, ["hls", id, a, name]) => self.hls(&req, id, a, name, far).await,
            _ => text(StatusCode::NOT_FOUND, "not found"),
        }
    }

    async fn upload(&self, req: Req) -> Resp {
        self.clean(false);
        let _ = tokio::fs::create_dir_all(&self.dir).await;
        let id = crate::util::random_token(12);
        let dest = self.dir.join(format!("{id}.media"));
        let Ok(mut f) = tokio::fs::File::create(&dest).await else {
            return text(StatusCode::INTERNAL_SERVER_ERROR, "cannot write");
        };
        let mut body = req.into_body();
        let mut n = 0u64;
        while let Some(frame) = body.frame().await {
            let Ok(frame) = frame else {
                let _ = tokio::fs::remove_file(&dest).await;
                return text(StatusCode::BAD_REQUEST, "upload broken off");
            };
            if let Some(d) = frame.data_ref() {
                n += d.len() as u64;
                if n > self.max_bytes || f.write_all(d).await.is_err() {
                    drop(f);
                    let _ = tokio::fs::remove_file(&dest).await;
                    return text(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "file too large (PLAYER_MAX_GB)",
                    );
                }
            }
        }
        let _ = f.flush().await;
        drop(f);
        let out = tokio::process::Command::new(&self.ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(&dest)
            .stdin(Stdio::null())
            .output()
            .await;
        let info: serde_json::Value = out
            .ok()
            .and_then(|o| serde_json::from_slice(&o.stdout).ok())
            .unwrap_or_default();
        let streams = info["streams"].as_array().cloned().unwrap_or_default();
        let pick = |kind: &str| -> Vec<serde_json::Value> {
            streams
                .iter()
                .filter(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1)
                .map(|s| {
                    serde_json::json!({
                        "codec": s["codec_name"], "lang": s["tags"]["language"], "title": s["tags"]["title"],
                        "channels": s["channels"], "width": s["width"], "height": s["height"],
                    })
                })
                .collect()
        };
        let duration: f64 = info["format"]["duration"]
            .as_str()
            .and_then(|d| d.parse().ok())
            .unwrap_or(0.0);
        let video = pick("video");
        if video.is_empty() && pick("audio").is_empty() {
            let _ = tokio::fs::remove_file(&dest).await;
            return text(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "no sound or picture found in this file",
            );
        }
        json(serde_json::json!({ "id": id, "duration": duration, "video": video, "audio": pick("audio"), "subs": pick("subtitle") }).to_string())
    }

    /// ffmpeg arguments for one start time and sound track: copies what browsers play, converts the rest
    /// does this encoder open on this PC? (listed by ffmpeg is not enough: it needs the chip and driver)
    async fn works(&self, video: Encoder) -> bool {
        let mut args: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "quiet",
            "-f",
            "lavfi",
            "-i",
            "color=black:size=640x360:rate=25",
            "-frames:v",
            "5",
        ]
        .map(String::from)
        .into();
        args.extend(video.iter().map(|s| s.to_string()));
        args.extend(["-f", "null", "-"].map(String::from));
        let run = ffmpeg_command(&self.ffmpeg, &args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        matches!(
            tokio::time::timeout(Duration::from_secs(10), run).await,
            Ok(Ok(s)) if s.success()
        )
    }

    async fn encoder(&self) -> Encoder {
        self.encoder
            .get_or_init(|| async {
                if self.hardware {
                    for e in HARDWARE {
                        if self.works(e).await {
                            say!("player", "video conversion uses {}", e[1]);
                            return e;
                        }
                    }
                }
                X264
            })
            .await
    }

    /// ffmpeg converting to MP4 on its standard output, with the first piece already read: a
    /// hardware encoder that does not start (all its sessions in use, say) is replaced by x264
    async fn start_stream(
        &self,
        file: &PathBuf,
        t: f64,
        a: usize,
        far: bool,
    ) -> Option<(Child, ChildStdout, Vec<u8>)> {
        let mut video = if far { FAR } else { self.encoder().await };
        loop {
            let mut args = self.args(file, t, a, video).await;
            args.extend(
                [
                    "-f",
                    "mp4",
                    "-movflags",
                    "frag_keyframe+empty_moov+default_base_moof",
                    "pipe:1",
                ]
                .map(String::from),
            );
            let mut child = ffmpeg_command(&self.ffmpeg, &args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .ok()?;
            let mut stdout = child.stdout.take()?;
            if let Some(err) = child.stderr.take() {
                tokio::spawn(async move {
                    use tokio::io::AsyncBufReadExt;
                    let mut l = tokio::io::BufReader::new(err).lines();
                    while let Ok(Some(line)) = l.next_line().await {
                        say!("player", "{line}");
                    }
                });
            }
            let mut first = vec![0; 64 * 1024];
            let n = stdout.read(&mut first).await.unwrap_or(0);
            if n == 0 && video != X264 && !far && !child.wait().await.is_ok_and(|s| s.success()) {
                say!("player", "{} did not start: using libx264", video[1]);
                video = X264;
                continue;
            }
            first.truncate(n);
            return Some((child, stdout, first));
        }
    }

    async fn inside(&self, file: &PathBuf) -> serde_json::Value {
        if let Some(v) = self.seen.lock().unwrap().get(file) {
            return v.clone();
        }
        let args = ["-v", "error", "-print_format", "json", "-show_streams"].map(String::from);
        let out = ffmpeg_command(&self.ffprobe, &args)
            .arg(file)
            .output()
            .await;
        let info: Option<serde_json::Value> = out
            .ok()
            .and_then(|o| serde_json::from_slice(&o.stdout).ok());
        if let Some(v) = &info {
            let mut l = self.seen.lock().unwrap();
            if l.len() > 100 {
                l.clear();
            }
            l.insert(file.clone(), v.clone());
        }
        info.unwrap_or_default()
    }

    async fn args(&self, file: &PathBuf, t: f64, a: usize, video: Encoder) -> Vec<String> {
        let far = video == FAR;
        let info = self.inside(file).await;
        let streams = info["streams"].as_array().cloned().unwrap_or_default();
        let v = streams
            .iter()
            .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
        let auds: Vec<&serde_json::Value> = streams
            .iter()
            .filter(|s| s["codec_type"] == "audio")
            .collect();
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-nostdin".into(),
        ];
        if t > 0.0 {
            args.extend(["-ss".into(), format!("{t:.3}")]);
        }
        args.extend(["-i".into(), file.to_string_lossy().into()]);
        if let Some(v) = v {
            args.extend(["-map".into(), "0:V:0".into()]);
            let plain_h264 = v["codec_name"] == "h264"
                && v["pix_fmt"] == "yuv420p"
                && v["height"].as_u64().unwrap_or(0) <= 2160;
            if plain_h264 && !far {
                args.extend(["-c:v".into(), "copy".into()]);
            } else {
                args.extend(video.iter().map(|s| s.to_string()));
                args.extend(
                    [
                        "-vf",
                        if far {
                            "scale='min(854,iw)':-2"
                        } else {
                            "scale='min(1920,iw)':-2"
                        },
                        "-g",
                        "48",
                    ]
                    .map(String::from),
                );
            }
        } else {
            args.push("-vn".into());
        }
        if !auds.is_empty() {
            let a = a.min(auds.len() - 1);
            args.extend(["-map".into(), format!("0:a:{a}")]);
            if auds[a]["codec_name"] == "aac"
                && auds[a]["channels"].as_u64().unwrap_or(2) <= 2
                && !far
            {
                args.extend(["-c:a".into(), "copy".into()]);
            } else {
                let rate = if far { "64k" } else { "192k" };
                args.extend(["-c:a", "aac", "-b:a", rate, "-ac", "2"].map(String::from));
            }
        }
        args.extend(["-sn", "-dn", "-map_metadata", "-1"].map(String::from));
        args
    }

    async fn stream(&self, req: &Req, id: &str, far: bool) -> Resp {
        let Some(file) = self.file_of(id) else {
            return text(StatusCode::NOT_FOUND, "gone (upload it again)");
        };
        let t: f64 = query(req, "t")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            .max(0.0);
        let a: usize = query(req, "a").and_then(|v| v.parse().ok()).unwrap_or(0);
        let Some((child, stdout, first)) = self.start_stream(&file, t, a, far).await else {
            return text(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg did not start");
        };
        // the child lives as long as the stream: a closed tab stops ffmpeg
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let keep = child.clone();
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from(first))])
            .chain(tokio_util::io::ReaderStream::with_capacity(
                stdout,
                64 * 1024,
            ))
            .map_ok(move |b: Bytes| {
                let _ = &keep;
                Frame::data(b)
            });
        let mut r = Response::new(BodyExt::boxed(StreamBody::new(stream)));
        r.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
        r.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        r
    }

    async fn subs(&self, req: &Req, id: &str) -> Resp {
        let Some(file) = self.file_of(id) else {
            return text(StatusCode::NOT_FOUND, "gone");
        };
        let s: usize = query(req, "s").and_then(|v| v.parse().ok()).unwrap_or(0);
        let out = tokio::process::Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&file)
            .args(["-map", &format!("0:s:{s}"), "-f", "webvtt", "pipe:1"])
            .stdin(Stdio::null())
            .output()
            .await;
        match out {
            Ok(o) if o.status.success() => {
                let mut r = text(
                    StatusCode::OK,
                    String::from_utf8_lossy(&o.stdout).to_string(),
                );
                r.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/vtt; charset=utf-8"),
                );
                r
            }
            _ => text(
                StatusCode::UNPROCESSABLE_ENTITY,
                "these subtitles are pictures (not text) and cannot be shown",
            ),
        }
    }

    /// HLS (Safari plays only that from a stream): ffmpeg writes the parts as it goes
    async fn hls(&self, req: &Req, id: &str, a: &str, name: &str, far: bool) -> Resp {
        let Some(file) = self.file_of(id) else {
            return text(StatusCode::NOT_FOUND, "gone");
        };
        let Ok(a) = a.parse::<usize>() else {
            return text(StatusCode::NOT_FOUND, "not found");
        };
        let dir = self
            .dir
            .join(format!("{id}-hls-{a}{}", if far { "-jauh" } else { "" }));
        let asked = dir.join("diminta");
        let list = dir.join("index.m3u8");
        // begun, and given up when nobody watched any more: from the start again
        if dir.join("ditinggal").exists() {
            let _ = tokio::fs::remove_dir_all(&dir).await;
        }
        let begin = !dir.exists();
        let _ = tokio::fs::create_dir_all(&dir).await;
        let _ = tokio::fs::write(&asked, b"").await;
        if begin {
            let video = if far { FAR } else { self.encoder().await };
            let out: Vec<String> = [
                "-f",
                "hls",
                "-hls_time",
                "4",
                "-hls_playlist_type",
                "event",
                "-hls_segment_filename",
            ]
            .map(String::from)
            .into_iter()
            .chain([
                dir.join("s%05d.ts").to_string_lossy().into(),
                list.to_string_lossy().into(),
            ])
            .collect();
            let mut args = self.args(&file, 0.0, a, video).await;
            args.extend(out.iter().cloned());
            // what to run instead should the hardware encoder not start
            let mut fallback = None;
            if video != X264 && !far {
                let mut args = self.args(&file, 0.0, a, X264).await;
                args.extend(out);
                fallback = Some(args);
            }
            let ffmpeg = self.ffmpeg.clone();
            let spawn = move |args: &[String]| {
                ffmpeg_command(&ffmpeg, args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            };
            if let Ok(mut child) = spawn(&args) {
                let file = file.clone();
                let list = list.clone();
                let (asked, left) = (asked.clone(), dir.join("ditinggal"));
                tokio::spawn(async move {
                    // stops when the upload is cleaned away
                    loop {
                        tokio::select! {
                            status = child.wait() => {
                                let failed = !status.is_ok_and(|s| s.success()) && !list.exists();
                                match fallback.take().filter(|_| failed).and_then(|a| spawn(&a).ok()) {
                                    Some(next) => child = next,
                                    None => break,
                                }
                            }
                            _ = tokio::time::sleep(Duration::from_secs(30)) => {
                                // the upload was cleaned away, or the page closed long ago
                                let quiet = std::fs::metadata(&asked).and_then(|m| m.modified()).ok()
                                    .and_then(|t| t.elapsed().ok()).is_some_and(|t| t > LEFT);
                                if quiet { let _ = std::fs::write(&left, b""); }
                                if quiet || !file.exists() { let _ = child.kill().await; break; }
                            }
                        }
                    }
                });
            }
        }
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return text(StatusCode::NOT_FOUND, "not found");
        }
        let p = dir.join(name);
        for _ in 0..60 {
            if p.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let ct = if name.ends_with(".m3u8") {
            "application/vnd.apple.mpegurl"
        } else {
            "video/mp2t"
        };
        let mut r = send_file(
            req.headers(),
            req.method(),
            &p,
            FileOpts {
                content_type: Some(ct),
                gzip: false,
                ..Default::default()
            },
        )
        .await;
        r.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// needs ffmpeg and ffprobe on PATH; does nothing without them
    #[tokio::test]
    async fn converts_and_falls_back_to_x264() {
        let dir = std::env::temp_dir().join(format!("hs-media-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("in.avi");
        let args: Vec<String> = [
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=25",
            "-t",
            "1",
            "-c:v",
            "mpeg4",
        ]
        .map(String::from)
        .into();
        let mut make = ffmpeg_command(&"ffmpeg".into(), &args);
        if !make.arg(&file).status().await.is_ok_and(|s| s.success()) {
            return;
        }
        let media = Media {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            dir: dir.clone(),
            max_bytes: 0,
            hardware: true,
            // as if a hardware encoder had been picked and then could not open
            encoder: tokio::sync::OnceCell::new_with(Some(&["-c:v", "no_such_encoder"])),
            seen: Default::default(),
        };
        let (mut child, mut out, mut mp4) = media.start_stream(&file, 0.0, 0, false).await.unwrap();
        out.read_to_end(&mut mp4).await.unwrap();
        assert!(child.wait().await.unwrap().success());
        assert_eq!(&mp4[4..8], b"ftyp");
        // away: small and light, whatever the file is, and what it holds was asked for once
        let far = media.args(&file, 0.0, 0, FAR).await.join(" ");
        assert!(
            far.contains("-maxrate 700k") && far.contains("min(854,iw)"),
            "{far}"
        );
        assert_eq!(media.seen.lock().unwrap().len(), 1);
        assert!(media.works(X264).await);
        assert!(!media.works(&["-c:v", "no_such_encoder"]).await);
        let _ = std::fs::remove_dir_all(dir);
    }
}
