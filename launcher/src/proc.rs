//! The apps' processes: started at launch (chat) or on first use (everything else), restarted when
//! they exit or hang, stopped again after a quiet while. Each app runs in its own Windows job object,
//! so stopping it stops whatever it started too, and closing the launcher (even from Task Manager)
//! stops them all.
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::watch;

use crate::say;
use crate::util::now_secs;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Stopped,
    Starting,
    Ready,
}

#[derive(Clone)]
pub enum Policy {
    /// started with the launcher and kept running
    Always,
    /// started by the first request; stopped after `idle` without use (None: kept once started)
    OnDemand { idle: Option<Duration> },
}

/// what to run; `prepare` runs (blocking) before every start, for downloads or config files
pub struct Spec {
    pub name: String,
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    /// ready once this port accepts connections
    pub port: u16,
    /// path on `port` that must answer (any HTTP status) for the app to count as alive
    pub health: Option<String>,
    pub start_timeout: Duration,
    pub policy: Policy,
    pub prepare: Option<Box<dyn Fn() -> Result<(), String> + Send + Sync>>,
    /// asks the app to close by itself before it is killed (none needs it now)
    pub stop: Option<Box<dyn Fn() + Send + Sync>>,
}

pub struct Service {
    pub spec: Spec,
    phase_tx: watch::Sender<Phase>,
    want: watch::Sender<bool>,
    last_used: AtomicU64,
    active: AtomicUsize,
    started_at: AtomicU64,
    pid: AtomicU64,
    stopping_all: AtomicBool,
    kill_now: Mutex<Option<Killer>>,
}

pub struct Activity(Arc<Service>);

impl Drop for Activity {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        self.0.last_used.store(now_secs(), Ordering::SeqCst);
    }
}

impl Service {
    pub fn new(spec: Spec) -> Arc<Service> {
        let (phase_tx, _) = watch::channel(Phase::Stopped);
        let always = matches!(spec.policy, Policy::Always);
        let (want, _) = watch::channel(always);
        let s = Arc::new(Service {
            spec,
            phase_tx,
            want,
            last_used: AtomicU64::new(now_secs()),
            active: AtomicUsize::new(0),
            started_at: AtomicU64::new(0),
            pid: AtomicU64::new(0),
            stopping_all: AtomicBool::new(false),
            kill_now: Mutex::new(None),
        });
        tokio::spawn(s.clone().run());
        tokio::spawn(s.clone().watchdog());
        s
    }

    pub fn phase(&self) -> Phase {
        *self.phase_tx.borrow()
    }

    /// marks the app as in use for as long as the returned value lives
    pub fn activity(self: &Arc<Self>) -> Activity {
        self.active.fetch_add(1, Ordering::SeqCst);
        self.last_used.store(now_secs(), Ordering::SeqCst);
        Activity(self.clone())
    }

    /// starts the app when it is not running and waits until it answers
    pub async fn ensure_up(self: &Arc<Self>) -> bool {
        self.last_used.store(now_secs(), Ordering::SeqCst);
        if self.phase() == Phase::Ready {
            return true;
        }
        self.resume();
        let mut rx = self.phase_tx.subscribe();
        let wait = async {
            loop {
                if *rx.borrow_and_update() == Phase::Ready {
                    return true;
                }
                if rx.changed().await.is_err() {
                    return false;
                }
            }
        };
        tokio::time::timeout(self.spec.start_timeout, wait)
            .await
            .unwrap_or(false)
    }

    /// stops the app (until it is wanted again)
    pub fn stop(&self) {
        self.want.send_replace(false);
    }

    /// starts it again (after stop)
    pub fn resume(&self) {
        self.want.send_if_modified(|w| !std::mem::replace(w, true));
    }

    fn wanted(&self) -> bool {
        *self.want.borrow()
    }

    /// stops it for good (launcher exit), waiting until the process is gone
    pub async fn shutdown(&self) {
        self.stopping_all.store(true, Ordering::SeqCst);
        self.stop();
        let mut rx = self.phase_tx.subscribe();
        let wait = if self.spec.stop.is_some() { 100 } else { 15 };
        let _ = tokio::time::timeout(Duration::from_secs(wait), async {
            while *rx.borrow_and_update() != Phase::Stopped {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
        if let Some(k) = self.kill_now.lock().unwrap().take() {
            k.kill();
        }
    }

    pub fn is_on_demand(&self) -> bool {
        matches!(self.spec.policy, Policy::OnDemand { .. })
    }

    async fn run(self: Arc<Self>) {
        let mut fails = 0u32;
        let mut want_rx = self.want.subscribe();
        loop {
            until(&mut want_rx, true).await;
            if self.stopping_all.load(Ordering::SeqCst) {
                return;
            }
            self.phase_tx.send_replace(Phase::Starting);
            if let Some(prep) = &self.spec.prepare {
                let s = self.clone();
                let r =
                    tokio::task::spawn_blocking(move || (s.spec.prepare.as_ref().unwrap())()).await;
                let _ = prep;
                if let Ok(Err(e)) | Err(e) = r.map_err(|e| e.to_string()) {
                    say!("launcher", "{}: not started: {e}", self.spec.label);
                    self.phase_tx.send_replace(Phase::Stopped);
                    self.want.send_replace(false);
                    continue;
                }
            }
            let t0 = now_secs();
            match self.spawn() {
                Err(e) => {
                    say!(
                        "launcher",
                        "{}: could not start {}: {e}",
                        self.spec.label,
                        self.spec.program.display()
                    );
                    self.phase_tx.send_replace(Phase::Stopped);
                    self.want.send_replace(false);
                    continue;
                }
                Ok((mut child, killer)) => {
                    let killer = Arc::new(killer);
                    *self.kill_now.lock().unwrap() = Some(killer.as_ref().clone());
                    self.started_at.store(now_secs(), Ordering::SeqCst);
                    if self.is_on_demand() {
                        say!("launcher", "{}: starting", self.spec.label);
                    }
                    // ready once the port answers
                    let port = self.spec.port;
                    let ready = async {
                        loop {
                            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                                .await
                                .is_ok()
                            {
                                return;
                            }
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                    };
                    let exited = tokio::select! {
                        _ = ready => None,
                        code = child.wait() => Some(code),
                        _ = until(&mut want_rx, false) => { self.soft_stop(&mut child).await; killer.kill(); let _ = child.wait().await; Some(Ok(Default::default())) }
                    };
                    let code = match exited {
                        None => {
                            self.phase_tx.send_replace(Phase::Ready);
                            if self.is_on_demand() {
                                say!(
                                    "launcher",
                                    "{}: ready after {}s",
                                    self.spec.label,
                                    now_secs() - t0
                                );
                            }
                            tokio::select! {
                                code = child.wait() => Some(code),
                                _ = until(&mut want_rx, false) => {
                                    self.soft_stop(&mut child).await;
                                    killer.kill();
                                    let _ = child.wait().await;
                                    None
                                }
                            }
                        }
                        Some(c) => Some(c),
                    };
                    self.pid.store(0, Ordering::SeqCst);
                    self.phase_tx.send_replace(Phase::Stopped);
                    killer.kill(); // whatever it left behind
                    if !self.wanted() || self.stopping_all.load(Ordering::SeqCst) {
                        if self.is_on_demand() && !self.stopping_all.load(Ordering::SeqCst) {
                            say!(
                                "launcher",
                                "{}: stopped (not used for a while; starts again when opened)",
                                self.spec.label
                            );
                        }
                        if self.stopping_all.load(Ordering::SeqCst) {
                            return;
                        }
                        continue;
                    }
                    let code = code.and_then(|c| c.ok()).and_then(|c| c.code());
                    fails = if now_secs() - t0 > 600 { 1 } else { fails + 1 };
                    let pause = 2u64.pow(fails.min(6)).min(60);
                    say!(
                        "launcher",
                        "{} exited (code {}); restarting in {pause}s",
                        self.spec.label,
                        code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(pause)) => {}
                        _ = until(&mut want_rx, false) => {}
                    }
                }
            }
        }
    }

    /// runs the app's own way of closing (if it has one) and gives it a minute to exit
    async fn soft_stop(self: &Arc<Self>, child: &mut tokio::process::Child) {
        if self.spec.stop.is_none() {
            return;
        }
        let s = self.clone();
        let ask = tokio::task::spawn_blocking(move || (s.spec.stop.as_ref().unwrap())());
        let _ = tokio::time::timeout(Duration::from_secs(90), async {
            let _ = ask.await;
            let _ = child.wait().await;
        })
        .await;
    }

    fn spawn(&self) -> std::io::Result<(tokio::process::Child, Killer)> {
        let s = &self.spec;
        let mut cmd = tokio::process::Command::new(&s.program);
        cmd.args(&s.args)
            .current_dir(&s.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in &s.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                #[cfg(target_os = "linux")]
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        let pid = child.id().unwrap_or(0);
        self.pid.store(pid as u64, Ordering::SeqCst);
        let killer = Killer::new(pid);
        if let Some(out) = child.stdout.take() {
            tokio::spawn(pump(s.name.clone(), out));
        }
        if let Some(err) = child.stderr.take() {
            tokio::spawn(pump(s.name.clone(), err));
        }
        Ok((child, killer))
    }

    /// stops it when unused for its idle time; restarts it when it stops answering (checked every 5 minutes; after a miss, 3 checks a minute apart)
    async fn watchdog(self: Arc<Self>) {
        let mut misses = 0;
        let mut tick = 0u64;
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            tick += 1;
            if self.phase() != Phase::Ready {
                misses = 0;
                continue;
            }
            if let Policy::OnDemand { idle: Some(idle) } = self.spec.policy {
                let quiet = now_secs().saturating_sub(self.last_used.load(Ordering::SeqCst));
                if self.active.load(Ordering::SeqCst) == 0 && quiet >= idle.as_secs() {
                    self.stop();
                    continue;
                }
            }
            let Some(path) = &self.spec.health else {
                continue;
            };
            // every 5 minutes while it answers; once a minute after a miss
            let every = if misses > 0 { 3 } else { 15 };
            if tick % every != 0 || now_secs() - self.started_at.load(Ordering::SeqCst) < 240 {
                continue;
            }
            let url = format!("http://127.0.0.1:{}{}", self.spec.port, path);
            let ok = tokio::task::spawn_blocking(move || {
                let r = ureq::get(&url).timeout(Duration::from_secs(20)).call();
                !matches!(r, Err(ureq::Error::Transport(_)))
            })
            .await
            .unwrap_or(true);
            if ok {
                misses = 0;
            } else {
                misses += 1;
                if misses >= 3 {
                    misses = 0;
                    say!(
                        "launcher",
                        "{} stopped answering; restarting it",
                        self.spec.label
                    );
                    if let Some(k) = self.kill_now.lock().unwrap().as_ref() {
                        k.kill();
                    }
                }
            }
        }
    }
}

async fn until(rx: &mut watch::Receiver<bool>, v: bool) {
    let _ = rx.wait_for(|w| *w == v).await.map(|_| ());
}

async fn pump(tag: String, r: impl AsyncRead + Unpin) {
    let mut lines = BufReader::new(r).split(b'\n');
    while let Ok(Some(raw)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&raw);
        let line = line.trim_end();
        if !line.is_empty() {
            crate::util::say(&tag, line);
        }
    }
}

/// stops a process and everything it started (a job object on Windows, a process group elsewhere)
#[derive(Clone)]
pub struct Killer(Arc<KillerInner>);

struct KillerInner {
    #[cfg(windows)]
    job: isize,
    #[cfg(unix)]
    pgid: i32,
}

#[cfg(windows)]
impl Killer {
    fn new(pid: u32) -> Killer {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::*;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                let hp = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if hp.is_null() {
                    crate::say!(
                        "launcher",
                        "process {pid}: could not open it to tie it to HomeSuite (error {})",
                        windows_sys::Win32::Foundation::GetLastError()
                    );
                } else {
                    if AssignProcessToJobObject(job, hp) == 0 {
                        crate::say!("launcher", "process {pid}: could not tie it to HomeSuite (error {}); it may outlive a crash", windows_sys::Win32::Foundation::GetLastError());
                    }
                    CloseHandle(hp);
                }
            }
            Killer(Arc::new(KillerInner { job: job as isize }))
        }
    }

    pub fn kill(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        if self.0.job != 0 {
            unsafe {
                TerminateJobObject(self.0.job as _, 1);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for KillerInner {
    fn drop(&mut self) {
        if self.job != 0 {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.job as _);
            }
        }
    }
}

#[cfg(unix)]
impl Killer {
    fn new(pid: u32) -> Killer {
        Killer(Arc::new(KillerInner { pgid: pid as i32 }))
    }

    pub fn kill(&self) {
        if self.0.pgid > 0 {
            unsafe {
                libc::kill(-self.0.pgid, libc::SIGTERM);
            }
            let pg = self.0.pgid;
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(8));
                unsafe {
                    libc::kill(-pg, libc::SIGKILL);
                }
            });
        }
    }
}
