//! Android: Google's own Android Emulator (an AVD with Google Play), run without a window, shown and
//! controlled in the browser through scrcpy's server (on the device) and a WebSocket (here).
//!
//! The emulator, adb and the Android image (about 2 GB) are fetched from Google on first use into
//! data\android\sdk; the virtual phone lives in data\android\avd. Nothing goes to C:\Users.
//! The emulator starts when the page is opened and stops after some idle minutes; it saves its state
//! when it stops, so the next start takes seconds instead of a full boot.
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::apps::Env;
use crate::proc::{Phase, Policy, Service, Spec};
use crate::say;
use crate::util::*;

const REPO: &str = "https://dl.google.com/android/repository/";
const AVD: &str = "homesuite";

/// one stream setting: the page picks it, this side keeps the numbers within reason
pub struct Profile {
    pub max_size: u32,
    pub fps: u32,
    pub bitrate: u32,
}

pub fn profile(name: &str, cfg: &Cfg) -> Profile {
    match name {
        // still text and menus: fewer frames, more detail per frame
        "tajam" => Profile {
            max_size: 1280,
            fps: 10,
            bitrate: 800_000,
        },
        // games on a good connection (Wi-Fi at home)
        "lancar" => Profile {
            max_size: 1280,
            fps: 60,
            bitrate: 4_000_000,
        },
        // default: 24 fps and 540x960 fit a 1 Mbps line without blocks
        _ => Profile {
            max_size: cfg.num("ANDROID_MAX_SIZE", 960) as u32,
            fps: cfg.num("ANDROID_FPS", 24) as u32,
            bitrate: cfg.num("ANDROID_BITRATE", 850_000) as u32,
        },
    }
}

#[derive(Default, Clone)]
pub struct Progress {
    pub step: String,
    pub done: u64,
    pub total: u64,
}

pub struct Android {
    pub sdk: PathBuf,
    pub avd_home: PathBuf,
    pub server_jar: PathBuf,
    pub scrcpy_version: String,
    pub api: u32,
    pub tag: String,
    pub emu_port: u16,
    pub ram_mb: u64,
    pub cores: u64,
    pub gpu: String,
    pub extra_args: Vec<String>,
    pub audio: bool,
    pub env: Vec<(String, String)>,
    pub cfg: Cfg,
    pub installing: Mutex<Option<Progress>>,
    pub last_error: Mutex<Option<String>>,
    pub svc: OnceLock<Arc<Service>>,
    /// the viewer that is connected now; a new one takes over
    viewer: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

fn host_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macosx"
    } else {
        "linux"
    }
}

impl Android {
    pub fn new(e: &Env) -> Option<Arc<Android>> {
        let cfg = e.cfg;
        let jar = e.root.join("apps/android/scrcpy-server.jar");
        if !cfg.on("ANDROID_ENABLE") || !jar.exists() || !e.root.join("apps/android/web").is_dir() {
            return None;
        }
        let dir = e.data.join("android");
        let sdk = dir.join("sdk");
        let avd_home = dir.join("avd");
        let user_home = dir.join("user");
        for d in [&sdk, &avd_home, &user_home] {
            let _ = fs::create_dir_all(d);
        }
        let adb_port = cfg.port("ANDROID_ADB_PORT", 9427);
        let mut env = e.base_env("android");
        for (k, v) in [
            ("ANDROID_SDK_ROOT", &sdk),
            ("ANDROID_HOME", &sdk),
            ("ANDROID_AVD_HOME", &avd_home),
            ("ANDROID_USER_HOME", &user_home),
            ("ANDROID_EMULATOR_HOME", &user_home),
            ("ANDROID_PREFS_ROOT", &user_home),
        ] {
            env.push((k.into(), v.to_string_lossy().to_string()));
        }
        // Google Play images only let in an adb whose key they know: the emulator puts
        // <ANDROID_EMULATOR_HOME>\adbkey.pub into the phone at boot, and adb signs with the same key
        env.push((
            "ADB_VENDOR_KEYS".into(),
            user_home.join("adbkey").to_string_lossy().to_string(),
        ));
        env.push(("ANDROID_ADB_SERVER_PORT".into(), adb_port.to_string()));
        let version = fs::read_to_string(e.root.join("apps/android/scrcpy-version.txt"))
            .map(|s| s.trim().trim_start_matches('v').to_string())
            .unwrap_or_default();
        Some(Arc::new(Android {
            sdk,
            avd_home,
            server_jar: jar,
            scrcpy_version: version,
            api: cfg.num("ANDROID_API", 34) as u32,
            tag: cfg.str("ANDROID_IMAGE", "google_apis_playstore"),
            emu_port: {
                // the emulator's console port must be even, 5554..5682; adb is the next one
                let p = cfg.port("ANDROID_EMULATOR_PORT", 5582);
                if p % 2 == 1 {
                    p - 1
                } else {
                    p
                }
            },
            ram_mb: cfg.num("ANDROID_RAM_MB", 2048),
            cores: cfg.num("ANDROID_CORES", 2),
            gpu: cfg.str("ANDROID_GPU", "auto"),
            extra_args: cfg
                .str("ANDROID_EMULATOR_ARGS", "")
                .split_whitespace()
                .map(|s| s.to_string())
                .collect(),
            audio: cfg.on_or("ANDROID_AUDIO", true),
            env,
            cfg: cfg.clone(),
            installing: Mutex::new(None),
            last_error: Mutex::new(None),
            svc: OnceLock::new(),
            viewer: Mutex::new(None),
        }))
    }

    pub fn serial(&self) -> String {
        format!("emulator-{}", self.emu_port)
    }

    fn emulator_exe(&self) -> PathBuf {
        self.sdk.join("emulator").join(format!("emulator{EXE}"))
    }

    fn adb_exe(&self) -> PathBuf {
        self.sdk.join("platform-tools").join(format!("adb{EXE}"))
    }

    fn image_rel(&self) -> String {
        format!("system-images/android-{}/{}/x86_64/", self.api, self.tag)
    }

    pub fn installed(&self) -> bool {
        self.emulator_exe().exists()
            && self.adb_exe().exists()
            && self.sdk.join(self.image_rel()).join("system.img").exists()
    }

    /// what the page shows
    pub fn status(&self) -> String {
        let phase = self
            .svc
            .get()
            .map(|s| format!("{:?}", s.phase()).to_lowercase())
            .unwrap_or_else(|| "stopped".into());
        let prog = self.installing.lock().unwrap().clone();
        serde_json::json!({
            "installed": self.installed(),
            "installing": prog.as_ref().map(|p| serde_json::json!({"step": p.step, "done": p.done, "total": p.total})),
            "error": self.last_error.lock().unwrap().clone(),
            "phase": phase,
            "api": self.api,
            "image": self.tag,
        })
        .to_string()
    }

    /// the service that runs the emulator itself
    pub fn spec(self: &Arc<Self>) -> Spec {
        let me = self.clone();
        let prepare: Box<dyn Fn() -> Result<(), String> + Send + Sync> = Box::new(move || {
            if !me.installed() {
                return Err(
                    "Android is not installed yet (open the Android page and press Pasang)".into(),
                );
            }
            me.write_avd().map_err(|e| format!("AVD: {e}"))?;
            me.adb_key()?;
            me.accel_check()
        });
        let me = self.clone();
        let stop: Box<dyn Fn() + Send + Sync> = Box::new(move || {
            // "emu kill" makes the emulator save its state (quick boot) and exit
            let _ = me.adb(&["-s", &me.serial(), "emu", "kill"]).output();
            for _ in 0..80 {
                if std::net::TcpStream::connect(("127.0.0.1", me.emu_port)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let _ = me.adb(&["kill-server"]).output();
        });
        let mut args: Vec<String> = vec![
            "-avd".into(),
            AVD.into(),
            "-no-window".into(),
            "-port".into(),
            self.emu_port.to_string(),
            "-no-boot-anim".into(),
            "-gpu".into(),
            self.gpu.clone(),
            "-memory".into(),
            self.ram_mb.to_string(),
            "-cores".into(),
            self.cores.to_string(),
            "-netdelay".into(),
            "none".into(),
            "-netspeed".into(),
            "full".into(),
            "-no-metrics".into(),
        ];
        args.extend(self.extra_args.iter().cloned());
        let idle = match self.cfg.num("ANDROID_IDLE_MIN", 15) {
            0 => None,
            m => Some(Duration::from_secs(m * 60)),
        };
        Spec {
            name: "android".into(),
            label: "Android".into(),
            program: self.emulator_exe(),
            args: args.into_iter().map(Into::into).collect(),
            env: self.env.clone(),
            cwd: self.sdk.join("emulator"),
            port: self.emu_port,
            health: None,
            start_timeout: Duration::from_secs(240),
            // always on demand: a phone that runs while nobody looks at it only eats memory
            policy: Policy::OnDemand { idle },
            prepare: Some(prepare),
            stop: Some(stop),
        }
    }

    pub fn adb(&self, args: &[&str]) -> std::process::Command {
        let mut c = hidden_command(self.adb_exe());
        c.args(args).stdin(Stdio::null());
        for (k, v) in &self.env {
            c.env(k, v);
        }
        c
    }

    async fn adb_out(&self, args: &[&str]) -> Result<String, String> {
        let mut c = tokio::process::Command::from(self.adb(args));
        c.kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o = tokio::time::timeout(Duration::from_secs(60), c.output())
            .await
            .map_err(|_| "adb did not answer".to_string())?
            .map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    /// adb's key pair, made once before the first boot (see ADB_VENDOR_KEYS)
    fn adb_key(&self) -> Result<(), String> {
        let key = self
            .env
            .iter()
            .find(|(k, _)| k == "ADB_VENDOR_KEYS")
            .map(|(_, v)| PathBuf::from(v))
            .unwrap();
        if key.exists() && key.with_extension("pub").exists() {
            return Ok(());
        }
        let o = self
            .adb(&["keygen", &key.to_string_lossy()])
            .output()
            .map_err(|e| format!("adb keygen: {e}"))?;
        if !key.with_extension("pub").exists() {
            return Err(format!(
                "adb keygen: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        Ok(())
    }

    /// the AVD's two files, written at every start (paths follow the folder when it moves)
    fn write_avd(&self) -> std::io::Result<()> {
        let avd = self.avd_home.join(format!("{AVD}.avd"));
        fs::create_dir_all(&avd)?;
        fs::write(
            self.avd_home.join(format!("{AVD}.ini")),
            format!(
                "avd.ini.encoding=UTF-8\npath={}\ntarget=android-{}\n",
                avd.display(),
                self.api
            ),
        )?;
        let play = self.tag.contains("playstore");
        let config = format!(
            "AvdId={AVD}\navd.ini.displayname=HomeSuite\navd.ini.encoding=UTF-8\n\
             abi.type=x86_64\nhw.cpu.arch=x86_64\nimage.sysdir.1={}\ntag.id={}\ntag.display={}\n\
             PlayStore.enabled={}\nhw.ramSize={}\nhw.cpu.ncore={}\nvm.heapSize=256\n\
             hw.lcd.width=720\nhw.lcd.height=1280\nhw.lcd.density=320\nhw.initialOrientation=portrait\n\
             hw.keyboard=yes\nhw.mainKeys=no\nhw.gpu.enabled=yes\nhw.gpu.mode={}\n\
             disk.dataPartition.size={}G\nhw.sdCard=no\nhw.audioInput=no\n\
             hw.camera.back=none\nhw.camera.front=none\nhw.gps=no\nhw.sensors.proximity=no\n\
             hw.sensors.magnetic_field=no\nhw.sensors.orientation=yes\nshowDeviceFrame=no\n\
             fastboot.forceColdBoot=no\nfastboot.forceFastBoot=yes\nfirstboot.bootFromDownloadableSnapshot=no\n",
            self.image_rel(),
            self.tag,
            if play { "Google Play" } else { "Google APIs" },
            if play { "true" } else { "false" },
            self.ram_mb,
            self.cores,
            self.gpu,
            self.cfg.num("ANDROID_DISK_GB", 8),
        );
        let path = avd.join("config.ini");
        if fs::read_to_string(&path).ok().as_deref() != Some(config.as_str()) {
            fs::write(path, config)?;
        }
        Ok(())
    }

    /// is the CPU's virtualisation usable (on Windows: the "Windows Hypervisor Platform" feature)?
    fn accel_check(&self) -> Result<(), String> {
        let mut c = hidden_command(self.emulator_exe());
        c.arg("-accel-check").stdin(Stdio::null());
        for (k, v) in &self.env {
            c.env(k, v);
        }
        let o = c.output().map_err(|e| e.to_string())?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        if o.status.success() {
            *self.last_error.lock().unwrap() = None;
            return Ok(());
        }
        let first = text
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with("accel"))
            .collect::<Vec<_>>()
            .join(" ");
        let msg = if cfg!(windows) {
            format!("Virtualisasi CPU belum bisa dipakai emulator ({first}). Jalankan Aktifkan-Android.cmd sebagai administrator, lalu restart PC.")
        } else {
            format!("no CPU virtualisation for the emulator: {first}")
        };
        *self.last_error.lock().unwrap() = Some(msg.clone());
        Err(msg)
    }

    // ------------------------------------------------------------------------------- install
    /// fetches the emulator, adb and the Android image from Google (in a thread; the page shows progress)
    pub fn start_install(self: &Arc<Self>) -> bool {
        {
            let mut g = self.installing.lock().unwrap();
            if g.is_some() {
                return false;
            }
            *g = Some(Progress {
                step: "Mencari versi terbaru".into(),
                ..Default::default()
            });
        }
        *self.last_error.lock().unwrap() = None;
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.install();
            if let Err(e) = &r {
                say!("launcher", "Android: install failed: {e}");
                *me.last_error.lock().unwrap() = Some(format!("Gagal memasang: {e}"));
            } else {
                say!("launcher", "Android: installed in {}", me.sdk.display());
            }
            *me.installing.lock().unwrap() = None;
        });
        true
    }

    fn set_step(&self, step: &str, done: u64, total: u64) {
        *self.installing.lock().unwrap() = Some(Progress {
            step: step.into(),
            done,
            total,
        });
    }

    fn install(&self) -> Result<(), String> {
        if self.installed() {
            return Ok(());
        }
        say!(
            "launcher",
            "Android: fetching the emulator and the Android image from Google (about 2 GB, once)"
        );
        let repo = get_text(&format!("{REPO}repository2-3.xml"))?;
        let os = host_os();
        let mut parts = vec![];
        if !self.adb_exe().exists() {
            let a = find_archive(&repo, "platform-tools", os).ok_or("platform-tools not listed")?;
            parts.push((
                "adb",
                format!("{REPO}{}", a.url),
                a,
                PathBuf::from("platform-tools"),
                self.sdk.clone(),
            ));
        }
        if !self.emulator_exe().exists() {
            let a = find_archive(&repo, "emulator", os).ok_or("emulator not listed")?;
            parts.push((
                "emulator",
                format!("{REPO}{}", a.url),
                a,
                PathBuf::from("emulator"),
                self.sdk.clone(),
            ));
        }
        let img = self.sdk.join(self.image_rel());
        if !img.join("system.img").exists() {
            let base = format!("{REPO}sys-img/{}/", self.tag);
            let list = get_text(&format!("{base}sys-img2-3.xml"))?;
            let path = format!("system-images;android-{};{};x86_64", self.api, self.tag);
            let a = find_archive(&list, &path, os)
                .ok_or_else(|| format!("{path} is not offered by Google"))?;
            parts.push((
                "image",
                format!("{base}{}", a.url),
                a,
                PathBuf::from("x86_64"),
                img.parent().unwrap().to_path_buf(),
            ));
        }
        let total: u64 = parts.iter().map(|p| p.2.size).sum();
        let mut before = 0u64;
        let dl = self.sdk.join(".download");
        fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
        for (what, url, a, top, into) in parts {
            let label = match what {
                "adb" => "Mengunduh adb",
                "emulator" => "Mengunduh emulator",
                _ => "Mengunduh image Android",
            };
            let zip = dl.join(format!("{what}.zip"));
            self.download(&url, &zip, &a.sha1, |n| {
                self.set_step(label, before + n, total)
            })?;
            before += a.size;
            self.set_step("Membongkar", before, total);
            fs::create_dir_all(&into).map_err(|e| e.to_string())?;
            let dest = into.join(&top);
            let _ = fs::remove_dir_all(&dest);
            unzip(&zip, &into).map_err(|e| format!("{what}: {e}"))?;
            if !dest.exists() {
                return Err(format!(
                    "{what}: the archive has no {} folder",
                    top.display()
                ));
            }
            let _ = fs::remove_file(&zip);
        }
        let _ = fs::remove_dir_all(&dl);
        // the emulator looks for these two folders to recognise an SDK
        let _ = fs::create_dir_all(self.sdk.join("platforms"));
        let _ = fs::create_dir_all(self.sdk.join("licenses"));
        let _ = fs::write(
            self.sdk.join("licenses/android-sdk-license"),
            "\n24333f8a63b6825ea9c5514f83c2829b004d1fee\n",
        );
        self.write_avd().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn download(
        &self,
        url: &str,
        to: &Path,
        sha1: &str,
        progress: impl Fn(u64),
    ) -> Result<(), String> {
        // a finished download from an earlier try is used again
        if !sha1.is_empty() && file_sha1(to).as_deref() == Some(sha1) {
            return Ok(());
        }
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(120))
            .build();
        let resp = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
        let mut r = resp.into_reader();
        let mut f = fs::File::create(to).map_err(|e| e.to_string())?;
        let mut h = Sha1::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut n = 0u64;
        let mut last = std::time::Instant::now();
        loop {
            let k = r.read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
            if k == 0 {
                break;
            }
            f.write_all(&buf[..k]).map_err(|e| e.to_string())?;
            h.update(&buf[..k]);
            n += k as u64;
            if last.elapsed() > Duration::from_millis(500) {
                progress(n);
                last = std::time::Instant::now();
            }
        }
        f.flush().map_err(|e| e.to_string())?;
        let got = hex(&h.finalize());
        if !sha1.is_empty() && got != sha1 {
            let _ = fs::remove_file(to);
            return Err(format!("{url}: checksum does not match (download broken?)"));
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------- viewing
    /// one browser showing the phone: video (and sound) to it, touches and keys from it
    pub async fn session<S>(self: Arc<Self>, ws: WebSocketStream<S>, prof: Profile)
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (mut sink, mut source) = ws.split();
        // the newest viewer wins: an older tab is told and let go
        let (bye_tx, mut bye_rx) = tokio::sync::oneshot::channel();
        if let Some(old) = self.viewer.lock().unwrap().replace(bye_tx) {
            let _ = old.send(());
        }
        let (tx, mut rx) = mpsc::channel::<Message>(16);
        let writer = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(m).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let status = |tx: &mpsc::Sender<Message>, msg: &str| {
            let _ = tx.try_send(Message::text(
                serde_json::json!({"t": "status", "msg": msg}).to_string(),
            ));
        };
        let fail = |tx: mpsc::Sender<Message>, msg: String| async move {
            let _ = tx
                .send(Message::text(
                    serde_json::json!({"t": "error", "msg": msg}).to_string(),
                ))
                .await;
        };

        let Some(svc) = self.svc.get().cloned() else {
            return;
        };
        if !self.installed() {
            fail(tx, "Android belum dipasang".into()).await;
            let _ = writer.await;
            return;
        }
        let _busy = svc.activity();
        if svc.phase() != Phase::Ready {
            status(&tx, "Menyalakan Android…");
        }
        let up = tokio::select! {
            up = svc.ensure_up() => up,
            _ = &mut bye_rx => false,
        };
        if !up {
            let why =
                self.last_error.lock().unwrap().clone().unwrap_or_else(|| {
                    "Emulator tidak mau menyala; lihat logs\\homesuite.log".into()
                });
            fail(tx, why).await;
            let _ = writer.await;
            return;
        }
        let r = tokio::select! {
            r = self.clone().stream(tx.clone(), &mut source, prof) => r,
            _ = &mut bye_rx => Err("Android dibuka di tab atau perangkat lain".into()),
        };
        if let Err(e) = r {
            fail(tx, e).await;
        } else {
            drop(tx);
        }
        let _ = writer.await;
    }

    async fn wait_boot(&self, tx: &mpsc::Sender<Message>) -> Result<(), String> {
        let serial = self.serial();
        // the adb server is started on its own, with no pipes of ours: a server that inherited the
        // pipes of a command whose output is read would keep that read from ever ending
        let mut start = tokio::process::Command::from(self.adb(&["start-server"]));
        start
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(false);
        let _ = tokio::time::timeout(Duration::from_secs(30), start.status()).await;
        let t0 = std::time::Instant::now();
        let mut said = false;
        loop {
            match self
                .adb_out(&["-s", &serial, "shell", "getprop", "sys.boot_completed"])
                .await
            {
                Ok(v) if v.trim() == "1" => return Ok(()),
                Err(e) if e.contains("unauthorized") && t0.elapsed() > Duration::from_secs(120) => {
                    return Err("Android menolak adb (unauthorized). Matikan Android, hapus folder data\\android\\avd, lalu buka lagi.".into());
                }
                _ => {}
            }
            if !said {
                let _ = tx.try_send(Message::text(
                    serde_json::json!({"t": "status", "msg": "Android sedang booting…"})
                        .to_string(),
                ));
                said = true;
            }
            if t0.elapsed() > Duration::from_secs(600) {
                return Err("Android tidak selesai booting dalam 10 menit".into());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn stream<R>(
        self: Arc<Self>,
        tx: mpsc::Sender<Message>,
        source: &mut R,
        prof: Profile,
    ) -> Result<(), String>
    where
        R: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
            + Unpin,
    {
        self.wait_boot(&tx).await?;
        let serial = self.serial();
        self.adb_out(&[
            "-s",
            &serial,
            "push",
            &self.server_jar.to_string_lossy(),
            "/data/local/tmp/scrcpy-server.jar",
        ])
        .await
        .map_err(|e| format!("adb push: {e}"))?;
        let scid: u32 = rand::random::<u32>() & 0x7fff_ffff;
        let socket = format!("scrcpy_{scid:08x}");
        let local = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            l.local_addr().map_err(|e| e.to_string())?.port()
        };
        self.adb_out(&[
            "-s",
            &serial,
            "forward",
            &format!("tcp:{local}"),
            &format!("localabstract:{socket}"),
        ])
        .await
        .map_err(|e| format!("adb forward: {e}"))?;
        let _unforward = Unforward(self.clone(), local);
        let audio = self.audio;
        let mut args = vec![
            "-s".to_string(),
            serial.clone(),
            "shell".into(),
            "CLASSPATH=/data/local/tmp/scrcpy-server.jar".into(),
            "app_process".into(),
            "/".into(),
            "com.genymobile.scrcpy.Server".into(),
            self.scrcpy_version.clone(),
            format!("scid={scid:08x}"),
            "log_level=info".into(),
            "tunnel_forward=true".into(),
            "video_codec=h264".into(),
            format!("max_size={}", prof.max_size.clamp(320, 2560)),
            format!("max_fps={}", prof.fps.clamp(1, 60)),
            format!("video_bit_rate={}", prof.bitrate.clamp(200_000, 20_000_000)),
            "cleanup=true".into(),
            "power_off_on_close=false".into(),
            "clipboard_autosync=false".into(),
        ];
        if audio {
            args.push("audio_codec=opus".into());
            args.push("audio_bit_rate=64000".into());
        } else {
            args.push("audio=false".into());
        }
        let mut server = tokio::process::Command::from(
            self.adb(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>()),
        );
        server
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut server = server.spawn().map_err(|e| format!("scrcpy: {e}"))?;
        if let Some(o) = server.stdout.take() {
            tokio::spawn(log_lines("android", o));
        }
        if let Some(o) = server.stderr.take() {
            tokio::spawn(log_lines("android", o));
        }

        // the first socket gets a dummy byte once the server listens, then the device name
        let mut video = None;
        for _ in 0..100 {
            if let Ok(mut s) = TcpStream::connect(("127.0.0.1", local)).await {
                let mut b = [0u8; 1];
                if let Ok(Ok(1)) =
                    tokio::time::timeout(Duration::from_secs(2), s.read(&mut b)).await
                {
                    video = Some(s);
                    break;
                }
            }
            if let Ok(Some(_)) = server.try_wait() {
                return Err("scrcpy server stopped (see logs\\homesuite.log)".into());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let mut video = video.ok_or("scrcpy server did not answer")?;
        // the other sockets next; the device name follows only once all of them are connected
        let audio_sock = if audio {
            Some(
                TcpStream::connect(("127.0.0.1", local))
                    .await
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let control = TcpStream::connect(("127.0.0.1", local))
            .await
            .map_err(|e| e.to_string())?;
        let mut name = [0u8; 64];
        tokio::time::timeout(Duration::from_secs(30), video.read_exact(&mut name))
            .await
            .map_err(|_| "scrcpy server sent nothing".to_string())?
            .map_err(|e| e.to_string())?;
        let name = String::from_utf8_lossy(&name)
            .trim_end_matches('\0')
            .to_string();
        let _ = video.set_nodelay(true);
        let _ = control.set_nodelay(true);
        let _ = tx
            .send(Message::text(
                serde_json::json!({"t": "meta", "name": name}).to_string(),
            ))
            .await;
        let (mut ctl_r, mut ctl_w) = control.into_split();

        let vtx = tx.clone();
        let video_task = async move { relay_media(video, vtx, true).await };
        let atx = tx.clone();
        let audio_task = async move {
            match audio_sock {
                Some(s) => relay_media(s, atx, false).await,
                None => std::future::pending().await,
            }
        };
        // device messages (clipboard, ...) are read and dropped, so the device never blocks on them
        let drain = async move {
            let mut buf = [0u8; 4096];
            loop {
                match ctl_r.read(&mut buf).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
            }
        };
        let input = async {
            while let Some(m) = source.next().await {
                match m {
                    Ok(Message::Binary(b)) => {
                        if b.is_empty() || b.len() > 300_000 || b[0] > 40 {
                            continue;
                        }
                        if ctl_w.write_all(&b).await.is_err() {
                            return;
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => return,
                    _ => {}
                }
            }
        };
        let r = tokio::select! {
            r = video_task => r,
            r = audio_task => r,
            _ = drain => Err("Android menutup koneksi".into()),
            _ = input => Ok(()),
            _ = server.wait() => Err("scrcpy server stopped".into()),
        };
        let _ = server.kill().await;
        r
    }
}

struct Unforward(Arc<Android>, u16);
impl Drop for Unforward {
    fn drop(&mut self) {
        let mut c = self.0.adb(&[
            "-s",
            &self.0.serial(),
            "forward",
            "--remove",
            &format!("tcp:{}", self.1),
        ]);
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// scrcpy's video or audio socket to the browser: one WebSocket message per packet,
/// [kind u8][pts u64 big endian][payload]; kind 0 video config, 1 video key frame, 2 video frame,
/// 3 new video size ([w u32][h u32]), 4 audio config, 5 audio packet
async fn relay_media(
    mut s: TcpStream,
    tx: mpsc::Sender<Message>,
    is_video: bool,
) -> Result<(), String> {
    let codec = s
        .read_u32()
        .await
        .map_err(|_| "no video from Android".to_string())?;
    if !is_video {
        if codec == 0 {
            // the device cannot capture sound: video only
            let _ = tx
                .send(Message::text(r#"{"t":"audio","codec":null}"#))
                .await;
            return std::future::pending().await;
        }
        if codec == 1 {
            return Err("scrcpy audio configuration error".into());
        }
        let _ = tx
            .send(Message::text(r#"{"t":"audio","codec":"opus"}"#))
            .await;
    } else if codec != u32::from_be_bytes(*b"h264") {
        return Err(format!("unexpected video codec {codec:#x}"));
    }
    let mut head = [0u8; 12];
    loop {
        s.read_exact(&mut head)
            .await
            .map_err(|_| "Android stream ended".to_string())?;
        if is_video && head[0] & 0x80 != 0 {
            let mut m = Vec::with_capacity(9);
            m.push(3u8);
            m.extend_from_slice(&head[4..12]);
            tx.send(Message::binary(m))
                .await
                .map_err(|_| "viewer gone")?;
            continue;
        }
        let pts_flags = u64::from_be_bytes(head[0..8].try_into().unwrap());
        let len = u32::from_be_bytes(head[8..12].try_into().unwrap()) as usize;
        if len > 16 << 20 {
            return Err("packet too large".into());
        }
        let config = pts_flags & (1 << 62) != 0;
        let key = pts_flags & (1 << 61) != 0;
        let pts = pts_flags & ((1 << 61) - 1);
        let mut m = vec![0u8; 9 + len];
        m[0] = match (is_video, config, key) {
            (true, true, _) => 0,
            (true, false, true) => 1,
            (true, false, false) => 2,
            (false, true, _) => 4,
            (false, false, _) => 5,
        };
        m[1..9].copy_from_slice(&pts.to_be_bytes());
        s.read_exact(&mut m[9..])
            .await
            .map_err(|_| "Android stream ended".to_string())?;
        tx.send(Message::binary(Bytes::from(m)))
            .await
            .map_err(|_| "viewer gone")?;
    }
}

async fn log_lines(tag: &'static str, r: impl tokio::io::AsyncRead + Unpin) {
    use tokio::io::AsyncBufReadExt;
    let mut lines = tokio::io::BufReader::new(r).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        let l = l.trim();
        if !l.is_empty() {
            say!(tag, "{l}");
        }
    }
}

/// prints the archives an install would fetch for this system (a check that Google's lists still parse)
pub fn check(cfg: &Cfg) -> Result<(), String> {
    let api = cfg.num("ANDROID_API", 34);
    let tag = cfg.str("ANDROID_IMAGE", "google_apis_playstore");
    let os = host_os();
    let repo = get_text(&format!("{REPO}repository2-3.xml"))?;
    let base = format!("{REPO}sys-img/{tag}/");
    let imgs = get_text(&format!("{base}sys-img2-3.xml"))?;
    let path = format!("system-images;android-{api};{tag};x86_64");
    let mut total = 0;
    for (what, xml, prefix) in [
        ("platform-tools", &repo, REPO.to_string()),
        ("emulator", &repo, REPO.to_string()),
        (path.as_str(), &imgs, base.clone()),
    ] {
        let a = find_archive(xml, what, os).ok_or_else(|| format!("{what}: not found for {os}"))?;
        println!(
            "{what}: {prefix}{} ({} MB, sha1 {})",
            a.url,
            a.size >> 20,
            a.sha1
        );
        if a.sha1.len() != 40 || a.size < 1_000_000 {
            return Err(format!("{what}: no checksum or size in Google's list"));
        }
        total += a.size;
    }
    println!("total {} MB", total >> 20);
    Ok(())
}

// ------------------------------------------------------------------------------- helpers
pub struct Archive {
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

/// the archive of a package for this OS on the stable channel, from Google's repository XML
pub fn find_archive(xml: &str, path: &str, os: &str) -> Option<Archive> {
    let re_pkg =
        regex_lite::Regex::new(r#"(?s)<remotePackage path="([^"]+)">(.*?)</remotePackage>"#)
            .unwrap();
    let re_arch = regex_lite::Regex::new(r"(?s)<archive>(.*?)</archive>").unwrap();
    let tag = |s: &str, t: &str| -> Option<String> {
        let re = regex_lite::Regex::new(&format!(r"(?s)<{t}(?:\s[^>]*)?>(.*?)</{t}>")).unwrap();
        re.captures(s).map(|c| c[1].trim().to_string())
    };
    for c in re_pkg.captures_iter(xml) {
        if &c[1] != path {
            continue;
        }
        let body = &c[2];
        if let Some(ch) = regex_lite::Regex::new(r#"<channelRef ref="([^"]+)""#)
            .unwrap()
            .captures(body)
        {
            if &ch[1] != "channel-0" {
                continue;
            }
        }
        for a in re_arch.captures_iter(body) {
            let a = &a[1];
            if let Some(h) = tag(a, "host-os") {
                if h != os {
                    continue;
                }
            }
            if let Some(arch) = tag(a, "host-arch") {
                if arch != "x64" && arch != "x86_64" {
                    continue;
                }
            }
            return Some(Archive {
                url: tag(a, "url")?,
                sha1: tag(a, "checksum").unwrap_or_default().to_lowercase(),
                size: tag(a, "size").and_then(|s| s.parse().ok()).unwrap_or(0),
            });
        }
    }
    None
}

fn get_text(url: &str) -> Result<String, String> {
    ureq::get(url)
        .timeout(Duration::from_secs(120))
        .call()
        .map_err(|e| format!("{url}: {e}"))?
        .into_string()
        .map_err(|e| format!("{url}: {e}"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn file_sha1(p: &Path) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    let mut h = Sha1::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(hex(&h.finalize()))
}

fn unzip(zip: &Path, into: &Path) -> Result<(), String> {
    let f = fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else {
            continue;
        };
        let out = into.join(rel);
        if e.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        #[cfg(unix)]
        if e.is_symlink() {
            let mut target = String::new();
            e.read_to_string(&mut target).map_err(|e| e.to_string())?;
            let _ = fs::remove_file(&out);
            let _ = std::os::unix::fs::symlink(target, &out);
            continue;
        }
        let mut w = fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut e, &mut w).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = e.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}
