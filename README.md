# VH Suite (HomeSuite Server)

Satu folder portabel (`HomeSuite-Server.exe` di Windows, `HomeSuite-Server` di Linux) yang menjalankan seluruh layanan pribadi, chat, dokumen, media, dan AI lokal langsung di komputer Anda — tanpa Docker, tanpa VM, tanpa langganan cloud.

*(Nama biner, folder data, dan nomor port tetap memakai `HomeSuite-Server` agar pembaruan dari versi HomeSuite lama berjalan mulus tanpa memutus konfigurasi.)*

| Aplikasi | Port | Isi |
|---|---|---|
| **Halaman awal & Desktop** | 9400 (http) | Portal semua aplikasi, **Desktop VH Suite** (`/desktop/`), status layanan, sertifikat HP, tombol backup |
| **VH Chat** | 9401 | WhatsApp, Instagram, dan email (Gmail, Yahoo, IMAP) dalam satu kotak masuk dengan telepon & video call: [gomuks](https://github.com/gomuks/gomuks) bertema WhatsApp + [Tuwunel](https://github.com/matrix-construct/tuwunel) + [mautrix-whatsapp](https://github.com/mautrix/whatsapp) + mautrix-instagram ([meta](https://github.com/mautrix/meta)) |
| **VH AI** | di Chat & `/hs-asisten/` | Asisten AI pribadi lokal ([llama.cpp](https://github.com/ggml-org/llama.cpp), tanpa agent harness pihak ketiga): jadwal, pengingat, baca chat yang diizinkan, usulan balasan, dokumen + pencarian makna lintas bahasa, MCP, Skills, browser otomatis, dan pemeriksa laptop |
| **VH Office** | 9402 | [newoffice](https://github.com/InledGroup/newoffice) (Word, Excel, PowerPoint di browser), bisa dipakai offline lengkap dengan font-nya |
| **VH PDF** | 9403 | [PdfCraft](https://github.com/storytold/pdfcraft) versi web, bisa jadi aplikasi default `.pdf` |
| **VH Cari** | 9404 | [degoog](https://github.com/degoog-org/degoog), mesin pencari gabungan tanpa pelacakan (ekstensi Google bawaan sudah terpasang) |
| **VH Pemutar** | 9406 | Pemutar video/musik PWA buatan sendiri: offline untuk format browser, `ffmpeg` di PC untuk sisanya |
| **VH Game** | 9407 | Game Boy, Game Boy Color, dan Game Boy Advance di browser ([mGBA WASM](https://github.com/thenick775/mgba)), simpanan tersinkron lewat PC |
| **VH Tube** | 8080 (http) | [TubeHaus](https://github.com/biolend83/tubehaus), YouTube tanpa iklan |
| **VH Reddit** | 8484 (http) | [Redlib](https://github.com/redlib-org/redlib) tanpa pelacakan |
| **VH RSS** | 7070 (http) | [yarr](https://github.com/nkanaev/yarr) dengan patch *Auto full text* |
| **VH File** | 8585 (http) | [FileBrowser Quantum](https://github.com/gtsteffaniak/filebrowser) |
| **VH Manga** | 4567 (http) | [Suwayomi-Server](https://github.com/Suwayomi/Suwayomi-Server) *(tidak ikut di paket Lite)* |

---

## Kenapa ada repo ini? (Kelebihan dibanding upstream)

Menjalankan selusin aplikasi self-hosted dari repo upstream masing-masing berarti mengurus banyak installer/container, sertifikat TLS terpisah, banyak runtime duplikat, backup yang terpecah, dan fitur yang belum saling terhubung. **VH Suite** menyatukan semuanya menjadi satu produk portabel dan menambahkan fitur inti yang **tidak tersedia di upstream**:

| Aspek | Upstream terpisah | VH Suite (`HomeSuite-Server`) |
|---|---|---|
| **Instalasi & operasional** | 12+ layanan/container terpisah, butuh Docker/WSL & setup manual tiap app | **Satu folder portabel** Windows & Linux (`HomeSuite-Server.exe`), tanpa Docker/VM; semua app dijaga oleh pengawas proses Rust (Windows Job Object) |
| **Jaringan, HTTPS & update** | Reverse proxy & sertifikat diurus sendiri; tiap app di-update terpisah | **Satu proxy HTTPS & CA lokal** (atau satu klik `Tailscale-HTTPS.cmd`), kompresi file web sekali saja, dan **update per komponen** (`components.json` + `component-*.zip`) |
| **Efisiensi runtime** | Banyak runtime duplikat (Node/Deno/Python kedua/Java penuh) | **Satu `bun`** (degoog, TubeHaus, tantangan yt-dlp — tanpa Deno), **`python -m yt_dlp`** (tanpa Python ganda), Java Manga dipangkas **`jlink`**, dan opsi paket **Lite** |
| **Chat, Email & Telepon** | `gomuks` polos; `matrimail` sering kehilangan email saat terputus; `mautrix-whatsapp` tanpa telepon web | **`gomuks` bertema WhatsApp** (bahasa Indonesia, filter, semat/bintang/arsip, antrean offline, hemat baterai 4 menit), **bridge Email IMAP/SMTP sendiri** di dalam launcher, serta **telepon & video call WhatsApp 1:1 dan grup** (`hscalls`/`meowcaller`) |
| **AI Pribadi** | Tidak ada asisten terintegrasi ke chat, dokumen, email, browser, dan sistem PC | **`VH AI` custom Rust** (tanpa harness pihak ketiga): baca chat aman (JSON saja), memori/jadwal deterministik, dokumen + pencarian makna lintas bahasa tanpa ONNX runtime, 15 Skills, MCP + OAuth, kontrol browser dengan persetujuan, usulan balasan, dan diagnostik laptop |
| **Offline & migrasi** | Konfigurasi & backup berbeda per aplikasi | **Portal/Office/PDF/Pemutar/Game tetap terbuka saat server mati** (diuji di Chrome tiap rilis), **backup harian hard link NTFS**, serta **`Pindah-PC.cmd` / `pindah-pc.sh`** lintas versi & OS (termasuk sandi email) |

---

## Ringan, Hemat Data, dan Portabel

- **Satu launcher Rust (`launcher/`)**: menjalankan seluruh layanan, HTTPS dengan CA lokal yang tetap sama antarversi (perangkat lama tidak perlu pasang ulang sertifikat), rute TubeHaus, email, asisten AI, backup, dan pembaruan.
- **Hemat kuota & cepat dibuka di HP**: respons chat dan halaman web dikirim terkompres; Chat, VH Tube, dan Manga menyimpan berkas di perangkat; Chat memberi *keepalive* tiap 4 menit (sebelumnya 15 detik) dan memutus sambungan saat tidak dilihat 1 menit di HP agar radio HP bisa istirahat.
- **Tetap jalan saat server mati**: halaman awal, VH Office, VH PDF, VH Pemutar, dan VH Game tetap bisa dibuka di perangkat yang sudah pernah membukanya ([`web/pwa/silent.js`](web/pwa/silent.js)), diverifikasi di Chrome pada setiap rilis (`build/offline-check.mjs`).
- **Tailscale opsional**: jalankan `Tailscale-HTTPS.cmd` untuk HTTPS ber-sertifikat asli di semua perangkat Tailnet tanpa memasang sertifikat lokal.
- **Portabel penuh**: tiap app mendapat `HOME`/`AppData`/`TEMP` sendiri di `data\home\<app>`, tidak menulis ke `C:\Users`.
- **Ikon & branding seragam**: seluruh 13 aplikasi menggunakan ikon `VH` cocoa-gold dengan warna khas masing-masing.

---

## Backup & Pindah PC

- **Backup harian otomatis** (juga lewat tombol portal, `Backup.cmd`/`Restore.cmd`, atau `restore.sh` di Linux) ke satu folder: berkas statis di-*hard link* (NTFS), hanya database dan pengaturan yang disalin, dan restore di drive yang sama cukup memindahkan folder.
- **Pemulihan lintas versi**: `Restore.cmd` mencari folder HomeSuite lama di PC dan memakai datanya tanpa mengubah folder asal; folder baru yang kosong juga menawarkannya saat pertama kali dibuka.
- **Pindah PC (`Pindah-PC.cmd` / `pindah-pc.sh`)**: ikut membawa sandi email yang normalnya hanya terbaca di PC asalnya. Alur migrasi `0.8.1 → rilis terbaru → folder baru → Linux → Windows` diuji pada setiap rilis ([`pindah.yml`](.github/workflows/pindah.yml), `build/move-check.py`).
- **Dari TubeHaus Server lama**: `HomeSuite-Server.exe --import-tubehaus <folder TubeHaus>`.
- Panduan pengguna lengkap: [`docs/BACA-SAYA.txt`](docs/BACA-SAYA.txt).

---

## VH Chat, Email & Telepon WhatsApp

- **Chat bergaya WhatsApp** ([`build/gomuks/patch_gomuks.py`](build/gomuks/patch_gomuks.py), [`web/gomuks/whatsapp.css`](web/gomuks/whatsapp.css)): filter *Semua / Belum dibaca / WhatsApp / Instagram / Email / Grup / Berbintang / Diarsipkan*, tata letak HP & laptop ([`web/gomuks/homesuite.css`](web/gomuks/homesuite.css)), bahasa Indonesia, tambah akun cukup isi nomor WhatsApp atau alamat email di **+**, notifikasi web push terenkripsi saat browser ditutup, klik kanan/tekan lama (*Sematkan*, *Bintangi*, *Arsipkan*, *Bisukan*, *Tandai belum dibaca*), pengiriman banyak gambar berurutan, serta antrean kirim offline (`hsclient.ts`, `warm.ts`, `prepare.ts`, `outbox.ts`). Pendaftaran akun baru: `/hs-register` di port 9401.
- **Email IMAP IDLE & SMTP bawaan** ([`launcher/src/email`](launcher/src/email)): satu chat per pengirim, dua arah (balasan, lampiran, status dibaca). Dibuat langsung di Rust karena `matrimail` kehilangan email yang datang saat terputus. Hubungkan lewat **+** → Email (`@emailbot`).
- **Telepon & Video Call WhatsApp** ([`build/whatsapp`](build/whatsapp)): suara dan video, 1:1 maupun grup, masuk/keluar, dan bisa mengundang orang saat panggilan berlangsung. Browser berbicara WebRTC (Opus 60 ms, ±0,3 MB/menit) ke paket `hscalls` di dalam `mautrix-whatsapp` berbasis [meowcaller](https://github.com/purpshell/meowcaller), dengan pemilihan multi-relay langsung (`relay_sides.go`), pemulihan kamera dan permintaan ulang frame yang hilang (`video_feedback.go`), pemulihan audio saat stream dimulai ulang, serta pencatatan statistik gambar di browser. Lewat UDP 9419 atau fallback ke port Chat bila UDP tertutup. *Tidak resmi (best-effort): dapat terpengaruh bila WhatsApp mengubah protokolnya; pesan chat tetap berjalan.*

---

## VH AI (Asisten)

Berjalan sebagai proses terpisah dari launcher ([`launcher/src/asisten`](launcher/src/asisten)) dengan akun Matrix `@asisten` dan antarmuka di [`web/asisten`](web/asisten). **Tidak menggunakan framework/agent harness pihak ketiga** — seluruh orkestrasi, tool calling, MCP, Skills, dan pembaca dokumen ditulis langsung dalam Rust.

- **Mesin lokal (`llama.cpp` Vulkan / CPU)**: tidur otomatis saat tidak dipakai. Pemilihan model otomatis menyesuaikan kartu grafis dengan target ≥ 15 token/detik ([`engine.rs`](launcher/src/asisten/engine.rs)); berkas `.gguf` sendiri juga didukung.
  - **Gemma 4 E4B**: pilihan bawaan seimbang untuk GPU 4 GB.
  - **Gemma 4 E2B (mode berpikir)**: ringan dan lebih teliti (uji internal 30 Des 2026: tugas dengan alat **22/30**, catatan dari chat **38/41**, balasan **10/12**; mode berpikir bisa dimatikan di *Atur*).
  - **Nemotron 3.5 Bolt E4B**: bisa dipilih di *Atur* dan mendukung gambar (uji internal 30 Des 2026: **26–27/30**, **40/41**, **10–11/12**; unduhan 6,1 GB).
  - **Qwen4-35B-A3B (MoE)**: tersedia untuk PC dengan RAM besar, dengan penyetelan otomatis empat mode eksekusi.
- **Akurat & aman secara arsitektur**:
  - Perintah pasti (pengingat, daftar, ingatan, tanggal/jam) ditangani kode deterministik tanpa menunggu model ([`orders.rs`](launcher/src/asisten/orders.rs), [`dates.rs`](launcher/src/asisten/dates.rs)).
  - Saat membaca chat, model lokal berjalan **tanpa alat apa pun** dan hanya mengeluarkan JSON terstruktur sehingga pesan orang lain tidak bisa memicu *prompt injection*. Chat pribadi dibedakan dari grup (di grup hanya pesan yang menyebut `@Anda` yang dicatat), **status & siaran WhatsApp diabaikan**, ajakan yang ditolak/belum dijawab tidak dijadikan rencana, dan perubahan jadwal memperbarui satu catatan yang sama (`ways.rs`).
  - Setiap tindakan keluar atas nama Anda (mengirim pesan, menekan tombol kirim/beli/ubah/hapus di [`browser.rs`](launcher/src/asisten/browser.rs) / [`browse.rs`](launcher/src/asisten/browse.rs)) **selalu meminta konfirmasi** dengan isi persis. Sandi, OTP, dan nomor kartu tidak pernah diisi.
- **Fitur kerja lengkap**: *Dokumen saya* (`docs.rs`) + pencarian makna lintas bahasa (`meaning.rs`, `potion-multilingual-128M` 1 byte/angka di disk tanpa ONNX runtime), 15 [`SKILL.md`](launcher/src/asisten/skill) bawaan, koneksi layanan **MCP + OAuth** (`connect.rs`), usulan & draf balasan WhatsApp/IG berbasis gaya penulisan Anda (`reply.rs`, dengan penanda opsional `dikirim oleh VHAI assistant`), serta **pemeriksa fakta** sebelum menjawab.
- **AI Online opsional**: bisa ditambah atau dihapus kapan saja di pengaturan; mode rahasia (`/lokal`) menjaga percakapan tetap di PC.
- **Pemeriksa Laptop** ([`launcher/src/laptop`](launcher/src/laptop)): memantau proses, layanan, dan startup tiap dua menit, memberi saran dari tabel yang dikenal, dan mencatat perubahan satu per satu agar bisa dikembalikan.
- **Evaluasi internal**: [`build/asisten`](build/asisten) (`asisten-uji.yml`, `asisten-nyata.yml`, `ai-online-uji.yml`, `berkas-model.yml`).

---

## VH Game

Emulator berjalan sepenuhnya di browser ([`web/game`](web/game)) sehingga tidak ada streaming gambar/suara lewat jaringan. PC hanya menyimpan ROM dan berkas kemajuan ([`launcher/src/games.rs`](launcher/src/games.rs)) dengan pengiriman per 1 MB (bisa dilanjutkan bila terputus), penomoran versi simpanan (`.sav` & save state) agar dua perangkat tidak saling menimpa, cadangan di folder `Lama`, serta tulis lokal IndexedDB + sinkronisasi service worker.

---

## Build, Uji Ketat & Rilis

- **Versi saat ini**: lihat [`RELEASE_VERSION`](RELEASE_VERSION) (`0.12.13`) dan catatan perubahan di [`RELEASE_NOTES.md`](RELEASE_NOTES.md) (`build/release-notes.sh`).
- **Paket Windows & Linux**: `.github/workflows/build.yml` membangun aset `web` (`gomuks` web + patch dan `newoffice`) di Linux, lalu membangun launcher & seluruh layanan di Windows (`win64`, `win64-lite` tanpa Manga, dan `component-*.zip`) serta Linux (`HomeSuite-Server-linux-x64.tar.gz`). Di Linux, Python 3 + `yt-dlp` diambil dari sistem (`pip install yt-dlp`), `ffmpeg` sudah ikut, dan tersedia `update.sh` serta `install-service.sh` (systemd).
- **Uji otomatis sebelum rilis**: seluruh komponen dijalankan dari folder berspasi, diperiksa endpoint HTTPS, pendaftaran chat & bot WhatsApp/IG, konversi video `ffmpeg`, PWA offline di Chrome, backup/restore saat berjalan, pembersihan proses saat launcher ditutup, ditambah workflow ketat [`launcher-uji.yml`](.github/workflows/launcher-uji.yml), [`telepon-uji.yml`](.github/workflows/telepon-uji.yml) (panggilan asli di Chrome), [`tubehaus-uji.yml`](.github/workflows/tubehaus-uji.yml), dan [`pindah.yml`](.github/workflows/pindah.yml). Pekerjaan publikasi menunggu seluruh uji lulus.
- **Rilis mingguan**: setiap Senin 03:23 UTC (10:23 WIB) membangun ulang dengan `yt-dlp`, `ffmpeg`, dan `MinGit` terbaru menjadi `vX.Y.Z-weekly.TANGGAL`; versi komponen lain mengikuti [`UPSTREAM.env`](UPSTREAM.env).

---

## Pembuat & Lisensi

Dibuat oleh **Dedy Van Hauten** ([LinkedIn](https://www.linkedin.com/in/dedyvanhauten/)).

Detail lisensi komponen pihak ketiga ada di `docs/licenses/NOTICES.txt`. Kode launcher di `launcher/` berlisensi MIT; komponen seperti `gomuks`, `newoffice`, `degoog`, `TubeHaus`, `Redlib`, dan `mautrix-whatsapp` berlisensi AGPL-3.0, dengan seluruh sumber dan perubahan VH Suite tersedia di repo ini.
