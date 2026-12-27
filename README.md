# HomeSuite Server untuk Windows

Satu folder portabel (`HomeSuite-Server.exe`) yang menjalankan di PC Windows Anda:

| App | Port | Isi |
|---|---|---|
| Halaman awal | 9400 (http) | link ke semua app, status, sertifikat untuk HP, tombol backup |
| **Chat** | 9401 | WhatsApp, Instagram, dan email (Gmail, Yahoo, IMAP) di server sendiri: [gomuks](https://github.com/gomuks/gomuks) dengan tampilan mirip WhatsApp + [Tuwunel](https://github.com/matrix-construct/tuwunel) + [mautrix-whatsapp](https://github.com/mautrix/whatsapp) dan mautrix-instagram ([meta](https://github.com/mautrix/meta)) |
| **Asisten** | di Chat | AI pribadi yang berjalan di PC sendiri ([llama.cpp](https://github.com/ggml-org/llama.cpp)): mencatat jadwal, tempat, lomba, dan tugas dari chat yang diizinkan, mengingatkan, menjawab, mencari, membuat dokumen, dan memeriksa laptopnya |
| **Office** | 9402 | [newoffice](https://github.com/InledGroup/newoffice) (ONLYOFFICE di browser), offline dengan font-nya |
| **PDF** | 9403 | [PdfCraft](https://github.com/storytold/pdfcraft) versi web, bisa jadi aplikasi default .pdf |
| **Cari** | 9404 | [degoog](https://github.com/degoog-org/degoog), mesin pencari gabungan |
| **Pemutar** | 9406 | pemutar video/musik PWA sendiri: offline untuk format browser, ffmpeg di PC untuk sisanya |
| **Game** | 9407 | Game Boy, Game Boy Color, Game Boy Advance di perangkat mana pun, simpanannya ikut lewat PC: [mGBA](https://github.com/thenick775/mgba) di browser |
| **TubeHaus** | 8080 (http) | [TubeHaus](https://github.com/biolend83/tubehaus), YouTube tanpa iklan |
| **Reddit** | 8484 (http) | [Redlib](https://github.com/redlib-org/redlib) |
| **RSS** | 7070 (http) | [yarr](https://github.com/nkanaev/yarr) dengan "Auto full text" |
| **File** | 8585 (http) | [FileBrowser Quantum](https://github.com/gtsteffaniak/filebrowser) |
| **Manga** | 4567 (http) | [Suwayomi-Server](https://github.com/Suwayomi/Suwayomi-Server) |

Repo ini menggabungkan HomeSuite dan TubeHaus Server for Windows. `HomeSuite-Server.exe` adalah
launcher dan web server dalam Rust (`launcher/`): https dengan sertifikat lokal sendiri (memakai CA yang
sama dengan versi lama, jadi perangkat yang sudah memasangnya tidak perlu memasang ulang), proxy,
rute TubeHaus, dan pengawas proses (Windows Job Object: menutup launcher menutup semua app).

Supaya ringan:
- Semua app menyala bersama HomeSuite dan tetap berjalan sampai HomeSuite ditutup; tiap app diatur agar hemat memori.
- Satu runtime JavaScript (bun) untuk mesin pencari, SABR TubeHaus, dan tantangan yt-dlp; tanpa deno.
- yt-dlp berjalan dengan Python bawaan (`python -m yt_dlp`), bukan yt-dlp.exe dengan Python kedua.
- Java untuk Manga dipangkas dengan jlink.
- Satu web server, satu sertifikat, satu Python, satu halaman awal; file web dikompres sekali saja.
- Hemat data di HP: pesan chat dan halaman semua app dikirim terkompres, file yang tidak berubah tidak dikirim
  ulang, dan TubeHaus di HP mulai dengan penghemat data (paling tinggi 480p).
- Cepat dibuka: Chat, TubeHaus, dan Manga menyimpan filenya di perangkat, jadi tidak bertanya ke server lagi untuk
  tiap file; Chat dan beranda TubeHaus menampilkan isi terakhir sambil mengambil yang baru.
- Hemat baterai: Chat memberi tanda hidup tiap 4 menit (dulu tiap 15 detik) dan memutus sambungan bila tidak dilihat
  selama satu menit di HP, supaya radio HP bisa istirahat.
- Halaman awal, Office, PDF, Pemutar, dan Game tetap terbuka saat server mati, juga bila PC-nya tidak menjawab sama
  sekali ([`web/pwa/silent.js`](web/pwa/silent.js)); tiap rilis diuji begitu di Chrome (`build/offline-check.mjs`).
- Update hanya mengunduh komponen yang berubah (`components.json` + `component-*.zip` di tiap Release).
- Portabel: setiap app mendapat HOME/AppData/TEMP sendiri di `data\home\<app>`, tidak ada yang ditulis ke C:\Users.

Backup harian otomatis (plus tombol dan `Backup.cmd`/`Restore.cmd`) mencakup semua data dan `homesuite.env`, berupa
folder: file yang tidak pernah berubah di-hard link (NTFS), hanya database dan pengaturan yang disalin,
dan restore di drive yang sama cukup memindahkan folder. `Restore.cmd` juga mencari folder HomeSuite lama (versi berapa
pun) di PC itu dan memakai datanya tanpa mengubahnya; folder baru yang masih kosong menawarkannya sendiri saat pertama
dibuka. "Backup untuk pindah PC" (`Pindah-PC.cmd`, Linux `pindah-pc.sh`) ikut membawa sandi email, yang selain itu
hanya terbaca di PC-nya. Pindah 0.8.1 → rilis terbaru → folder baru → Linux → Windows diuji di setiap rilis dengan isi di
tiap aplikasi ([`pindah.yml`](.github/workflows/pindah.yml), `build/move-check.py`). Saat mulai, server chat dan gomuks dinyalakan
dulu, lalu WhatsApp, lalu yang lain, dan manga terakhir.
Panduan lengkap: [`docs/BACA-SAYA.txt`](docs/BACA-SAYA.txt). Dari TubeHaus Server lama:
`HomeSuite-Server.exe --import-tubehaus <folder TubeHaus>`.

## Chat bergaya WhatsApp

Chat memakai gomuks: sinkron, enkripsi dan pencarian dikerjakan di PC, jadi halamannya ringan. Perubahan
HomeSuite ada di [`build/gomuks/patch_gomuks.py`](build/gomuks/patch_gomuks.py) dan
[`web/gomuks/whatsapp.css`](web/gomuks/whatsapp.css), diterapkan saat build di atas versi di `UPSTREAM.env`:

- Filter Semua / Belum dibaca / WhatsApp / Instagram / Email / Grup / Berbintang / Diarsipkan di atas daftar chat.
- Tata letak untuk HP dan laptop ([`web/gomuks/homesuite.css`](web/gomuks/homesuite.css)), kata-kata utama dalam
  bahasa Indonesia, tanpa baris teknis di antara pesan.
- **+** cukup diisi nomor WhatsApp atau alamat email, dan menyambungkan akun; Pengaturan sederhana di foto profil.
- Notifikasi di HP walau browser ditutup, lewat web push gomuks (terenkripsi), satu per chat.
- Langsung terbuka dari simpanan di perangkat, juga tanpa sambungan; pesan yang ditulis saat terputus antre lalu terkirim
  sekali ([`web/gomuks/src/api`](web/gomuks/src/api): `hsclient.ts` sambungan, `warm.ts` simpanan, `prepare.ts` menyiapkan
  chat teratas sekali per sambungan, `outbox.ts` antrean).
- Klik kanan (tekan lama di HP): **Sematkan** (tag `m.favourite`, selalu di atas), **Bintangi**
  (`u.starred`), **Arsipkan** (`u.archived`, sama dengan Cinny HomeSuite dulu, jadi arsip lama tetap
  terbaca), Bisukan, Tandai belum dibaca.
- Warna dan bubble mirip WhatsApp, terang dan gelap.
- Daftar akun baru: `/hs-register` di port Chat.

Email ([`launcher/src/email`](launcher/src/email)) adalah bridge sendiri di dalam launcher: IMAP IDLE dan SMTP, satu chat
per pengirim, dua arah (balasan, lampiran, status dibaca). Dibuat sendiri karena matrimail kehilangan email yang datang
saat ia terputus dan membuat satu chat per utas. Akun disambungkan lewat **+** > Email (`@emailbot`).

Telepon WhatsApp ([`build/whatsapp`](build/whatsapp)): suara dan video, satu orang atau grup, masuk dan keluar, bisa mengundang orang, lewat perangkat tertaut
milik bridge. Halaman Chat berbicara WebRTC (peredam gema browser, Opus 60 ms, ±0,3 MB per menit) dengan paket
`hscalls` di dalam mautrix-whatsapp; teleponnya sendiri dibuat pustaka [meowcaller](https://github.com/purpshell/meowcaller).
Suara lewat UDP 9419, atau lewat port Chat kalau UDP tertutup. Tidak resmi, jadi bisa berhenti bekerja bila WhatsApp
mengubah protokolnya; pesan tidak ikut terganggu. Panggilan antar akun Matrix (Element Call + LiveKit) belum disertakan.

## Asisten

Proses tersendiri dari launcher ([`launcher/src/asisten`](launcher/src/asisten)) dengan akun Matrix sendiri (`@asisten`), halamannya di
[`web/asisten`](web/asisten). Modelnya dijalankan llama.cpp (Vulkan, atau prosesor saja) dan tidur kalau tidak dipakai.

- Modelnya dipilih di PC itu sendiri: yang paling pandai yang muat di kartu grafis dan masih menulis ≥ 15 token per detik
  ([`engine.rs`](launcher/src/asisten/engine.rs)). Untuk kartu 4 GB itu Gemma 4 E4B; Qwen4 35B (MoE) bisa dicoba kalau RAM-nya cukup.
  File `.gguf` sendiri juga bisa.
- Yang pasti tidak diserahkan ke model: pengingat, daftar, ingatan, tanggal dan jam ([`orders.rs`](launcher/src/asisten/orders.rs),
  [`dates.rs`](launcher/src/asisten/dates.rs)). Tanggal dalam pesan dihitung dari kata-katanya, dan mengalahkan tanggal dari model.
- Membaca chat hanya dengan model di PC itu, dan tanpa alat apa pun: hasilnya hanya catatan berformat JSON, jadi pesan orang lain
  tidak bisa menyuruhnya berbuat sesuatu.
- Tiap perubahan kata-kata atau model diuji di CI dengan 38 chat dan 26 pertanyaan berbahasa Indonesia, poster, dan 46 rekaman suara
  ([`asisten-uji.yml`](.github/workflows/asisten-uji.yml), [`build/asisten`](build/asisten)).
- Yang keluar dari PC atas nama pemiliknya selalu ditanyakan dulu di chat, dengan isi yang persis: pesan ke orang lain, dan di
  browser setiap tombol yang mengirim, membeli, mengubah, atau menghapus ([`browse.rs`](launcher/src/asisten/browse.rs)). Kata sandi,
  kode, dan nomor kartu tidak pernah diisi.
- Laptop ([`launcher/src/laptop`](launcher/src/laptop)): melihat proses tiap dua menit (beberapa milidetik), layanan, dan yang ikut menyala; memberi
  saran dari tabel yang diketahui; mengubah satu per satu atas permintaan, tercatat dan bisa dikembalikan.

## Game

Emulatornya berjalan di browser ([`web/game`](web/game)), jadi tidak ada gambar atau suara yang lewat jaringan. PC hanya
menyimpan game dan kemajuannya ([`launcher/src/games.rs`](launcher/src/games.rs)): game dikirim per potong 1 MB dan
dilanjutkan bila terputus; kemajuan (`.sav` dan keadaan saat itu) punya nomor versi, sehingga dua perangkat yang
sama-sama maju tidak saling menimpa. Yang diganti disimpan di `Lama`. Di perangkat semuanya ditulis ke IndexedDB dulu,
juga saat tab ditutup mendadak, dan service worker mengirimnya begitu tersambung.

## Build

Versi Linux (`HomeSuite-Server-linux-x64.tar.gz`) dibangun otomatis sesudah Windows dan ditambahkan ke rilis yang sama.
Di Linux, Python 3 + yt-dlp diambil dari sistem (`pip install yt-dlp`); ffmpeg sudah ikut. `update.sh` mengambil paket
utuh, `install-service.sh` membuatnya menyala bersama komputer (systemd).

GitHub Actions (`.github/workflows/build.yml`) membangun semuanya: halaman gomuks + patch dan newoffice di Linux,
lalu di runner Windows launcher Rust, Tuwunel dan Redlib (Rust), mautrix-whatsapp dan yarr (Go),
degoog (Bun). `build/build.py` merakit folder (ditambah unduhan rilis: Bun, PdfCraft, TubeHaus,
Python + yt-dlp, ffmpeg, FileBrowser, Suwayomi-Server, MinGit), lalu semua app diuji jalan: https tiap
app, daftar akun chat dan bot WhatsApp, konversi pemutar, backup saat
berjalan dan restore, dan tidak ada proses tersisa setelah launcher dimatikan. `build/components.py`
memecah folder menjadi komponen update. Angka baru di `RELEASE_VERSION` membuat Release berisi zip
lengkap, zip lite (tanpa Manga), dan komponen update.

Rilis mingguan: tiap Senin 03:23 UTC (10:23 WIB) workflow membangun ulang dengan yt-dlp, ffmpeg dan MinGit
terbaru, lalu menerbitkan `vX.Y.Z-weekly.TANGGAL` bila semua uji lolos (`Update.cmd` mengambil rilis terbaru).
Versi komponen lain tetap mengikuti `UPSTREAM.env`. Bisa juga dijalankan manual: Actions → build → Run workflow
→ weekly. GitHub menonaktifkan jadwal di repo publik yang 60 hari tanpa aktivitas; aktifkan lagi di tab Actions.

Lisensi: lihat `docs/licenses/NOTICES.txt`. gomuks, newoffice, degoog, TubeHaus, Redlib, dan
mautrix-whatsapp berlisensi AGPL-3.0; sumber dan perubahan HomeSuite ada di repo ini.
