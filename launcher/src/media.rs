//! The media player's server half, only for files the browser cannot play itself (MKV with HEVC,
//! AVI, WMV, AC3/DTS sound, ...): the file is sent once, then ffmpeg streams it back as MP4 (or HLS
//! for Safari) from any point, with the sound track and subtitles asked for.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body::Frame;
use http_body_util::{BodyExt, StreamBody};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Response, StatusCode};
use tokio::io::AsyncWriteExt;

use crate::say;
use crate::web::*;

pub struct Media {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub dir: PathBuf,
    pub max_bytes: u64,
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

    pub async fn handle(&self, req: Req, _ctx: &Ctx) -> Resp {
        if !self.available() {
            return text(StatusCode::NOT_IMPLEMENTED, "ffmpeg is not in bin\\");
        }
        let path = req.uri().path().to_string();
        let parts: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
        match (req.method(), parts.as_slice()) {
            (&Method::GET, ["ping"]) => json("{\"ok\":true}"),
            (&Method::POST, ["upload"]) => self.upload(req).await,
            (&Method::GET, ["stream", f]) => {
                let id = f.trim_end_matches(".mp4").to_string();
                self.stream(&req, &id).await
            }
            (&Method::GET, ["subs", f]) => {
                let id = f.trim_end_matches(".vtt").to_string();
                self.subs(&req, &id).await
            }
            (&Method::GET, ["hls", id, a, name]) => self.hls(&req, id, a, name).await,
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
    async fn args(&self, file: &PathBuf, t: f64, a: usize) -> Vec<String> {
        let out = tokio::process::Command::new(&self.ffprobe)
            .args(["-v", "error", "-print_format", "json", "-show_streams"])
            .arg(file)
            .output()
            .await;
        let info: serde_json::Value = out
            .ok()
            .and_then(|o| serde_json::from_slice(&o.stdout).ok())
            .unwrap_or_default();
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
            if plain_h264 {
                args.extend(["-c:v".into(), "copy".into()]);
            } else {
                args.extend(
                    [
                        "-c:v",
                        "libx264",
                        "-preset",
                        "veryfast",
                        "-crf",
                        "23",
                        "-pix_fmt",
                        "yuv420p",
                        "-vf",
                        "scale='min(1920,iw)':-2",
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
            if auds[a]["codec_name"] == "aac" && auds[a]["channels"].as_u64().unwrap_or(2) <= 2 {
                args.extend(["-c:a".into(), "copy".into()]);
            } else {
                args.extend(["-c:a", "aac", "-b:a", "192k", "-ac", "2"].map(String::from));
            }
        }
        args.extend(["-sn", "-dn", "-map_metadata", "-1"].map(String::from));
        args
    }

    async fn stream(&self, req: &Req, id: &str) -> Resp {
        let Some(file) = self.file_of(id) else {
            return text(StatusCode::NOT_FOUND, "gone (upload it again)");
        };
        let t: f64 = query(req, "t")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            .max(0.0);
        let a: usize = query(req, "a").and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut args = self.args(&file, t, a).await;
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
        let mut cmd = tokio::process::Command::new(&self.ffmpeg);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let Ok(mut child) = cmd.spawn() else {
            return text(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg did not start");
        };
        let stdout = child.stdout.take().unwrap();
        if let Some(err) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut l = tokio::io::BufReader::new(err).lines();
                while let Ok(Some(line)) = l.next_line().await {
                    say!("player", "{line}");
                }
            });
        }
        // the child lives as long as the stream: a closed tab stops ffmpeg
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let keep = child.clone();
        let stream = tokio_util::io::ReaderStream::with_capacity(stdout, 64 * 1024).map_ok(
            move |b: Bytes| {
                let _ = &keep;
                Frame::data(b)
            },
        );
        let mut r = Response::new(StreamBody::new(stream).boxed());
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
    async fn hls(&self, req: &Req, id: &str, a: &str, name: &str) -> Resp {
        let Some(file) = self.file_of(id) else {
            return text(StatusCode::NOT_FOUND, "gone");
        };
        let Ok(a) = a.parse::<usize>() else {
            return text(StatusCode::NOT_FOUND, "not found");
        };
        let dir = self.dir.join(format!("{id}-hls-{a}"));
        let list = dir.join("index.m3u8");
        if !dir.exists() {
            let _ = tokio::fs::create_dir_all(&dir).await;
            let mut args = self.args(&file, 0.0, a).await;
            args.extend(
                [
                    "-f",
                    "hls",
                    "-hls_time",
                    "4",
                    "-hls_playlist_type",
                    "event",
                    "-hls_segment_filename",
                ]
                .map(String::from),
            );
            args.push(dir.join("s%05d.ts").to_string_lossy().into());
            args.push(list.to_string_lossy().into());
            let mut cmd = tokio::process::Command::new(&self.ffmpeg);
            cmd.args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            if let Ok(mut child) = cmd.spawn() {
                let file = file.clone();
                tokio::spawn(async move {
                    // stops when the upload is cleaned away
                    loop {
                        tokio::select! {
                            _ = child.wait() => break,
                            _ = tokio::time::sleep(Duration::from_secs(30)) => if !file.exists() { let _ = child.kill().await; break; }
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
