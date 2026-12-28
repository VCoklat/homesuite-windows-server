//! What is known about services, programs and tasks of Windows and Linux: what they are for, and what is missing
//! without them. Only what stands here is advised to go; anything else is told, and asked about at most.

/// under which circumstances it is not needed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    NoPrinter,
    NoBluetooth,
    NoRemote,
}

pub struct Known {
    /// the beginning of its name, in small letters; "=" in front: the whole name
    pub ids: &'static [&'static str],
    pub what: &'static str,
    /// what does not work any more without it
    pub loses: &'static str,
    pub when: When,
    /// nothing that people notice; or: think first
    pub safe: bool,
}

const fn k(
    ids: &'static [&'static str],
    what: &'static str,
    loses: &'static str,
    when: When,
    safe: bool,
) -> Known {
    Known {
        ids,
        what,
        loses,
        when,
        safe,
    }
}

use When::*;

#[rustfmt::skip]
pub static WINDOWS: &[Known] = &[
    k(&["=diagtrack", "=dmwappushservice"], "Telemetri Windows: mengirim data pemakaian ke Microsoft.", "Tidak ada yang terasa hilang.", Always, true),
    k(&["=inventorysvc"], "Pendataan aplikasi untuk pemeriksaan kecocokan Windows.", "Tidak ada yang terasa hilang.", Always, true),
    k(&["=spooler"], "Antrean cetak.", "Tidak bisa mencetak, juga ke \"Microsoft Print to PDF\", sampai dinyalakan lagi.", NoPrinter, false),
    k(&["=printnotify", "=printworkflowusersvc"], "Pemberitahuan printer.", "Hanya berguna kalau ada printer.", NoPrinter, true),
    k(&["=fax"], "Mengirim dan menerima faks.", "Faks.", Always, true),
    k(&["=mapsbroker"], "Peta offline untuk aplikasi Maps bawaan Windows.", "Peta offline di aplikasi Maps bawaan.", Always, true),
    k(&["=retaildemo"], "Mode pajangan toko.", "Tidak ada.", Always, true),
    k(&["=wisvc"], "Program Windows Insider (versi percobaan).", "Ikut Windows Insider.", Always, true),
    k(&["=wersvc"], "Mengirim laporan error ke Microsoft.", "Laporan error tidak dikirim.", Always, true),
    k(&["=wmpnetworksvc"], "Berbagi pustaka Windows Media Player di jaringan.", "Berbagi musik lewat Windows Media Player lama.", Always, true),
    k(&["=remoteregistry"], "Membuka registry PC ini dari PC lain.", "Tidak ada untuk pemakaian pribadi; tanpa ini lebih aman.", Always, true),
    k(&["=semgrsvc"], "Pembayaran NFC.", "Pembayaran dengan menempelkan perangkat.", Always, true),
    k(&["=scardsvr", "=scdeviceenum", "=scpolicysvc"], "Pembaca kartu pintar (smart card).", "Kartu pintar dan token USB bersertifikat, misalnya untuk bank atau tanda tangan elektronik.", Always, false),
    k(&["=cscservice"], "Offline Files: salinan folder jaringan kantor.", "Folder jaringan yang disimpan offline.", Always, true),
    k(&["=trkwks"], "Melacak file yang dipindah antar drive atau jaringan.", "Pintasan ke file yang pindah drive tidak memperbaiki diri.", Always, true),
    k(&["=wpcmonsvc"], "Kontrol orang tua.", "Batas waktu dan filter untuk akun anak.", Always, true),
    k(&["=ajrouter"], "Menghubungkan perangkat rumah pintar AllJoyn.", "Perangkat AllJoyn lama.", Always, true),
    k(&["=sharedrealitysvc", "=perceptionsimulation", "=mixedrealityopenxrsvc", "=spectrum"], "Kacamata Mixed Reality.", "Kacamata VR Windows Mixed Reality.", Always, true),
    k(&["=xblauthmanager", "=xblgamesave", "=xboxnetapisvc", "=xboxgipsvc"], "Layanan Xbox: login, simpanan game, dan aksesori.", "Game dari Xbox atau Microsoft Store tidak bisa login; simpanannya tidak tersinkron.", Always, false),
    k(&["=gameinputsvc", "=gameinputredistservice"], "Masukan gamepad untuk game baru; kadang memakai CPU tanpa alasan.", "Sebagian game tidak mengenali gamepad.", Always, false),
    k(&["=wsearch"], "Indeks pencarian Windows.", "Pencarian file di Explorer dan Outlook lebih lambat; mencari aplikasi di menu Mulai tetap jalan.", Always, false),
    k(&["=sysmain"], "Memuat aplikasi yang sering dipakai ke RAM lebih dulu (Superfetch).", "Aplikasi yang sering dipakai bisa terbuka sedikit lebih lambat. Dengan SSD bedanya kecil.", Always, false),
    k(&["=bthserv", "=btagservice", "=bthavctpsvc"], "Bluetooth.", "Perangkat Bluetooth tidak bisa tersambung.", NoBluetooth, true),
    k(&["=termservice", "=umrdpservice", "=sessionenv"], "Remote Desktop.", "PC ini tidak bisa dibuka lewat Remote Desktop.", NoRemote, true),
    k(&["=lfsvc"], "Lokasi.", "Aplikasi tidak tahu lokasi; zona waktu otomatis tidak jalan.", Always, false),
    k(&["=phonesvc", "=tapisrv"], "Telepon lewat modem atau aplikasi Phone Link.", "Menelepon lewat Phone Link.", Always, false),
    k(&["=ssdpsrv", "=upnphost"], "Menemukan perangkat lain di jaringan (UPnP).", "TV dan perangkat DLNA tidak terlihat; sebagian router tidak bisa membuka port sendiri.", Always, false),
    k(&["=sensorservice", "=sensrsvc", "=sensordataservice"], "Sensor cahaya dan putaran layar.", "Kecerahan otomatis dan putar layar di laptop yang punya sensornya.", Always, false),
    k(&["=vmms", "=vmcompute", "=hvhost"], "Hyper-V.", "Mesin virtual Hyper-V, WSL 2, dan Docker sampai dinyalakan lagi.", Always, false),
    k(&["=vmauthdservice", "=vmnetdhcp", "=vmware nat service", "=vmusbarbservice"], "VMware.", "Mesin virtual VMware sampai dinyalakan lagi.", Always, false),
    k(&["=vboxsds"], "VirtualBox.", "VirtualBox menyalakannya sendiri saat dibuka.", Always, true),
    k(&["=mysql", "mysql8", "mysql5", "postgresql", "mssql$", "=mssqlserver", "sqlagent$", "=sqlbrowser", "=sqlwriter", "=mongodb", "=redis", "=mariadb"], "Database untuk pengembangan.", "Aplikasi yang memakai database ini. Dengan \"Manual\" database dinyalakan hanya waktu perlu.", Always, false),
    k(&["=com.docker.service"], "Docker Desktop.", "Docker Desktop menyalakannya lagi saat dibuka.", Always, true),
    k(&["=nvtelemetrycontainer"], "Telemetri NVIDIA.", "Tidak ada; kartu grafis tetap normal.", Always, true),
    k(&["=nvcontainerlocalsystem", "=nvcontainernetworkservice", "=fvsvc"], "NVIDIA App/GeForce Experience: overlay, rekam layar, pembaruan driver.", "Overlay dan rekam layar NVIDIA. Kartu grafis tetap normal.", Always, false),
    k(&["=adobearmservice", "=agsservice", "=agmservice", "=adobeupdateservice"], "Pembaruan dan pemeriksaan lisensi Adobe.", "Aplikasi Adobe tidak memperbarui diri; sebagian memeriksanya saat dibuka.", Always, false),
    k(&["=hptouchpointanalyticsservice", "=hpsupportsolutionsframeworkservice", "=hp comm recover"], "Analitik dan bantuan HP.", "Saran dari aplikasi HP.", Always, true),
    k(&["=imcontrollerservice", "lenovovantageservice", "=udcservice"], "Lenovo Vantage.", "Pengaturan khusus Lenovo, misalnya batas cas baterai, bisa tidak diterapkan.", Always, false),
    k(&["=lms", "=jhi_service", "=wmiregistrationservice"], "Intel Management Engine, untuk pengelolaan PC kantor.", "Pengelolaan jarak jauh oleh kantor.", Always, false),
    k(&["=teamviewer", "=anydesk", "=rustdesk", "=chromoting", "=parsec"], "Remote dari jauh.", "Laptop ini tidak bisa diremote lewat aplikasi itu sampai aplikasinya dibuka.", Always, false),
    k(&["=bonjour service"], "Menemukan perangkat Apple dan printer di jaringan.", "AirPrint dan perangkat Apple di jaringan.", Always, false),
    k(&["=apple mobile device service"], "iPhone dan iPad lewat kabel.", "iTunes tidak melihat iPhone.", Always, false),
];

#[rustfmt::skip]
pub static LINUX: &[Known] = &[
    k(&["=cups.service", "=cups-browsed.service"], "Mencetak.", "Tidak bisa mencetak.", NoPrinter, true),
    k(&["=bluetooth.service"], "Bluetooth.", "Perangkat Bluetooth tidak bisa tersambung.", NoBluetooth, true),
    k(&["=modemmanager.service"], "Modem 4G/5G.", "Modem USB atau kartu SIM di laptop.", Always, true),
    k(&["=avahi-daemon.service"], "Menemukan perangkat lain di jaringan (nama .local).", "Alamat seperti laptop.local dan printer jaringan.", Always, false),
    k(&["=apport.service", "=whoopsie.service", "=kerneloops.service"], "Laporan error Ubuntu.", "Laporan error tidak dikirim.", Always, true),
    k(&["=multipathd.service", "=iscsid.service", "=open-iscsi.service"], "Penyimpanan jaringan untuk server besar.", "Disk iSCSI atau multipath.", Always, true),
    k(&["=lxd.service", "=docker.service", "=containerd.service"], "Kontainer.", "Kontainer yang seharusnya menyala sendiri.", Always, false),
    k(&["postgresql", "=mysql.service", "=mariadb.service", "=mongod.service", "=redis-server.service"], "Database.", "Aplikasi yang memakai database ini.", Always, false),
    k(&["=smbd.service", "=nmbd.service", "=nfs-server.service"], "Berbagi folder di jaringan.", "Folder yang dibagikan dari PC ini.", Always, false),
    k(&["=cloud-init.service", "=cloud-config.service", "=cloud-final.service"], "Penyiapan server di cloud.", "Tidak ada di laptop.", Always, true),
    k(&["=packagekit.service"], "Pembaruan lewat toko aplikasi.", "Toko aplikasi menyalakannya lagi saat dibuka.", Always, true),
    k(&["=networkmanager-wait-online.service"], "Menahan proses menyala sampai jaringan tersambung.", "Layanan yang butuh jaringan sejak awal bisa terlambat sedikit.", Always, false),
];

/// never touched, whoever asks: without them Windows, the network, the sound, the updates or HomeSuite do not work
#[rustfmt::skip]
pub static KEEP: &[&str] = &[
    "=appinfo", "=appmgmt", "=appxsvc", "=audioendpointbuilder", "=audiosrv", "=bfe", "=brokerinfrastructure", "=camsvc",
    "=certpropsvc", "=clipsvc", "=coremessagingregistrar", "=cryptsvc", "=dcomlaunch", "=deviceassociationservice",
    "=deviceinstall", "=dhcp", "=dispbrokerdesktopsvc", "=dnscache", "=dps", "=eventlog", "=eventsystem", "=fontcache",
    "=gpsvc", "=hidserv", "=icssvc", "=ikeext", "=installservice", "=iphlpsvc", "=keyiso", "=lanmanserver",
    "=lanmanworkstation", "=lmhosts", "=lsm", "=mpssvc", "=mdcoresvc", "=msiserver", "=ncbservice", "=netman", "=netprofm",
    "=netsetupsvc", "=nlasvc", "=nsi", "=plugplay", "=policyagent", "=power", "=profsvc", "=rasman", "=rpceptmapper", "=rpcss",
    "=samss", "=schedule", "=securityhealthservice", "=sens", "=sgrmbroker", "=sharedaccess", "=shellhwdetection", "=sppsvc",
    "=staterepository", "=storsvc", "=systemeventsbroker", "=tailscale", "=textinputmanagementservice",
    "=tabletinputservice", "=themes", "=timebrokersvc", "=tokenbroker", "=trustedinstaller", "=usermanager", "=usosvc",
    "=vaultsvc", "=vss", "=w32time", "=wcmsvc", "=wdnissvc", "=webthreatdefsvc", "=windefend", "=winhttpautoproxysvc", "=winmgmt",
    "=wlansvc", "=wpnservice", "=wscsvc", "=wuauserv", "=bits", "=dosvc", "=waasmedicsvc", "=nvdisplay.containerlocalsystem",
    "=esifsvc", "=dptftcs", "rtkaudio", "realtek", "intelaudioservice", "=homesuite", "wireguard", "=wslservice",
    // Linux
    "systemd", "dbus", "=networkmanager.service", "=wpa_supplicant.service", "=ssh.service", "=sshd.service", "=polkit.service",
    "=udisks2.service", "=upower.service", "=accounts-daemon.service", "=gdm.service", "=gdm3.service", "=sddm.service",
    "=lightdm.service", "=display-manager.service", "=tailscaled.service", "=thermald.service", "=power-profiles-daemon.service",
    "=tlp.service", "getty", "=cron.service", "=crond.service", "=rsyslog.service", "=apparmor.service", "=ufw.service",
    "=firewalld.service", "=unattended-upgrades.service", "homesuite", "=chrony.service", "=irqbalance.service",
];

/// telemetry among the planned tasks of Windows
#[rustfmt::skip]
pub static TASKS: &[(&str, &str)] = &[
    ("\\microsoft\\windows\\application experience\\microsoft compatibility appraiser", "Pemeriksaan kecocokan Windows (CompatTelRunner.exe); kadang membuat disk dan CPU sibuk lama."),
    ("\\microsoft\\windows\\application experience\\programdataupdater", "Pendataan aplikasi untuk Microsoft."),
    ("\\microsoft\\windows\\customer experience improvement program\\", "Program pengumpulan data pemakaian Microsoft."),
    ("\\microsoft\\windows\\feedback\\siuf\\", "Pengumpulan umpan balik Microsoft."),
    ("\\microsoft\\windows\\diskdiagnostic\\microsoft-windows-diskdiagnosticdatacollector", "Mengirim data disk ke Microsoft."),
    ("\\microsoft\\windows\\maps\\maps", "Pembaruan peta offline aplikasi Maps bawaan."),
    ("\\microsoft\\xblgamesave\\", "Sinkron simpanan game Xbox."),
];

/// what must go on starting with Windows: protection, sound, touchpad, keys of the laptop, the way in from outside
#[rustfmt::skip]
pub static STARTERS_KEEP: &[&str] = &[
    "securityhealth", "windows defender", "rtk", "realtek", "syntp", "synaptics", "etdctrl", "elan", "apoint", "alps", "waves",
    "nahimic", "igfx", "tailscale", "homesuite", "ctfmon", "hotkey", "fanctrl", "dolby", "touchpad", "wacom",
    // Linux
    "polkit", "keyring", "gnome-settings", "xdg-user-dirs", "pulseaudio", "pipewire", "at-spi", "nm-applet", "gsd-", "org.gnome.settingsdaemon",
    "ibus", "fcitx", "spice", "vmware-user", "im-launch", "snap-userd", "ubuntu-advantage",
];

/// "=name" the whole name, else its beginning
pub fn is(list: &[&str], id: &str) -> bool {
    let id = id.to_lowercase();
    list.iter().any(|x| match x.strip_prefix('=') {
        Some(x) => id == x,
        None => id.starts_with(x),
    })
}

pub fn of(id: &str) -> Option<&'static Known> {
    let l = if cfg!(windows) { WINDOWS } else { LINUX };
    l.iter().find(|x| is(x.ids, id))
}

pub fn is_starter_kept(title: &str, command: &str) -> bool {
    let (t, c) = (title.to_lowercase(), command.to_lowercase());
    STARTERS_KEEP.iter().any(|k| t.contains(k) || c.contains(k))
}

pub fn kept(id: &str) -> bool {
    is(KEEP, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_is_kept_is_advised_to_go() {
        for x in WINDOWS.iter().chain(LINUX) {
            for i in x.ids {
                assert!(!kept(i.trim_start_matches('=')), "{i}");
                assert_eq!(*i, i.to_lowercase());
            }
        }
        assert!(kept("Tailscale") && kept("WinDefend") && kept("systemd-resolved.service"));
        assert!(!kept("Spooler") && !kept("TailscaleUpdater"));
        assert!(is(&["mssql$"], "MSSQL$SQLEXPRESS") && !is(&["=lms"], "LMSomething"));
    }
}

/// Calls itself like a part of Windows, and does not lie in its folder: that is how harmful programs hide.
pub fn is_disguised(path: &str) -> bool {
    const OF_WINDOWS: &[&str] = &[
        "dwm.exe",
        "svchost.exe",
        "csrss.exe",
        "lsass.exe",
        "winlogon.exe",
        "services.exe",
        "smss.exe",
        "wininit.exe",
        "explorer.exe",
        "taskhostw.exe",
        "runtimebroker.exe",
        "sihost.exe",
        "conhost.exe",
        "fontdrvhost.exe",
        "spoolsv.exe",
    ];
    let p = path.to_lowercase().replace('/', "\\");
    let Some((folder, name)) = p.rsplit_once('\\') else {
        return false;
    };
    let folder = folder.trim_start_matches(r"\\?\");
    OF_WINDOWS.contains(&name)
        && !folder.get(1..).is_some_and(|f| {
            f == r":\windows" || f.starts_with(r":\windows\") && !f.contains(r"\temp")
        })
}

#[test]
fn who_hides() {
    for ok in [
        r"C:\Windows\System32\dwm.exe",
        r"C:\Windows\explorer.exe",
        r"D:\WINDOWS\SysWOW64\svchost.exe",
        r"C:\Program Files\Python\pythonw.exe",
        "",
        "dwm.exe",
    ] {
        assert!(!is_disguised(ok), "{ok}");
    }
    for bad in [
        r"C:\Users\a\AppData\Roaming\dwm.exe",
        r"C:\Windows\Temp\svchost.exe",
        r"C:\ProgramData\Microsoft\csrss.exe",
    ] {
        assert!(is_disguised(bad), "{bad}");
    }
}
