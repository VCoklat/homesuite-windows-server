//! The apps' processes: started at launch (chat) or on first use (everything else), restarted when
//! they exit or hang, stopped again after a quiet while. Each app runs in its own Windows job object,
//! so stopping it stops whatever it started too, and closing the launcher (even from Task Manager)
//! stops them all.
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::watch;

use crate::say;
use crate::util::now_secs;

/// while set, no app starts (a backup is copying their files)
static HOLD: AtomicBool = AtomicBool::new(false);

pub fn hold(on: bool) {
    HOLD.store(on, Ordering::SeqCst);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Stopped,
    Starting,
    Ready,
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
    pub prepare: Option<Box<dyn Fn() -> Result<(), String> + Send + Sync>>,
    /// asks the app (its process id) to close by itself before it is killed
    pub stop: Option<Box<dyn Fn(u32) + Send + Sync>>,
}

pub struct Service {
    pub spec: Spec,
    phase_tx: watch::Sender<Phase>,
    want: watch::Sender<bool>,
    started_at: AtomicU64,
    pid: AtomicU64,
    stopping_all: AtomicBool,
    kill_now: Mutex<Option<Killer>>,
}

impl Service {
    pub fn new(spec: Spec) -> Arc<Service> {
        let (phase_tx, _) = watch::channel(Phase::Stopped);
        // started by the launcher's start-up sequence (or an opened page), then kept running
        let (want, _) = watch::channel(false);
        let s = Arc::new(Service {
            spec,
            phase_tx,
            want,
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

    /// starts the app when it is not running and waits until it answers
    pub async fn ensure_up(self: &Arc<Self>) -> bool {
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

    pub fn wanted(&self) -> bool {
        *self.want.borrow()
    }

    /// stops it for good (launcher exit), waiting until the process is gone
    pub async fn shutdown(&self) {
        self.stopping_all.store(true, Ordering::SeqCst);
        self.stop();
        let mut rx = self.phase_tx.subscribe();
        let wait = if self.spec.stop.is_some() { 30 } else { 15 };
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

    async fn run(self: Arc<Self>) {
        let mut fails = 0u32;
        let mut want_rx = self.want.subscribe();
        loop {
            until(&mut want_rx, true).await;
            while HOLD.load(Ordering::SeqCst) && self.wanted() {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            if self.stopping_all.load(Ordering::SeqCst) {
                return;
            }
            if !self.wanted() {
                continue;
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

    /// runs the app's own way of closing (if it has one) and gives it a little time to exit
    async fn soft_stop(self: &Arc<Self>, child: &mut tokio::process::Child) {
        if self.spec.stop.is_none() {
            return;
        }
        let s = self.clone();
        let pid = self.pid.load(Ordering::SeqCst) as u32;
        let begun = std::time::Instant::now();
        let ask = tokio::task::spawn_blocking(move || (s.spec.stop.as_ref().unwrap())(pid));
        let done = tokio::time::timeout(Duration::from_secs(20), async {
            let _ = ask.await;
            let _ = child.wait().await;
        })
        .await;
        say!(
            "launcher",
            "{} {} after {:.1} s",
            self.spec.label,
            if done.is_ok() {
                "closed by itself"
            } else {
                "did not close by itself: ended"
            },
            begun.elapsed().as_secs_f32()
        );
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

    /// restarts it when it stops answering (checked every 5 minutes; after a miss, 3 checks a minute apart)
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

/// Asks a program to end by itself, as Ctrl+C in its window would: Java then closes its database, which otherwise loses
/// what was written in the last second. On Windows only a process in the program's own (unseen) console can do that:
/// this program once more, for a moment.
pub fn ask_to_end(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    if let Ok(me) = std::env::current_exe() {
        let _ = crate::util::hidden_command(me)
            .args(["--ctrl-c", &pid.to_string()])
            .status();
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
}

/// `--ctrl-c <process>`
pub fn ctrl_c(pid: u32) -> i32 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{
            AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
            CTRL_C_EVENT,
        };
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return 1;
        }
        SetConsoleCtrlHandler(None, 1);
        let ok = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0);
        std::thread::sleep(Duration::from_millis(200));
        FreeConsole();
        return i32::from(ok == 0);
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        1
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
