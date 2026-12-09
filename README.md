# HomeSuite Server untuk Windows

Satu folder portabel (`HomeSuite-Server.exe`) yang menjalankan di PC Windows Anda:

| App | Port | Isi |
|---|---|---|
| Halaman awal | 9400 (http) | link ke semua app, status, sertifikat untuk HP, tombol backup |
| **Chat** | 9401 | WhatsApp di server sendiri: [Cinny](https://github.com/cinnyapp/cinny) dengan tampilan mirip WhatsApp + [Tuwunel](https://github.com/matrix-construct/tuwunel) + [mautrix-whatsapp](https://github.com/mautrix/whatsapp), plus jembatan mautrix untuk [Telegram](https://github.com/mautrix/telegram), Messenger dan Instagram ([meta](https://github.com/mautrix/meta)), [LinkedIn](https://github.com/mautrix/linkedin), dan [X](https://github.com/mautrix/twitter), banyak akun |
| **Office** | 9402 | [newoffice](https://github.com/InledGroup/newoffice) (ONLYOFFICE di browser), offline dengan font-nya |
| **PDF** | 9403 | [PdfCraft](https://github.com/storytold/pdfcraft) versi web, bisa jadi aplikasi default .pdf |
| **Cari** | 9404 | [degoog](https://github.com/degoog-org/degoog), mesin pencari gabungan |
| **Pemutar** | 9406 | pemutar video/musik PWA sendiri: offline untuk format browser, ffmpeg di PC untuk sisanya |
| **TubeHaus** | 8080 (http) | [TubeHaus](https://github.com/biolend83/tubehaus), YouTube tanpa iklan |
| **Reddit** | 8484 (http) | [Redlib](https://github.com/redlib-org/redlib) |
| **RSS** | 7070 (http) | [yarr](https://github.com/nkanaev/yarr) dengan "Auto full text" |
| **File** | 8585 (http) | [FileBrowser Quantum](https://github.com/gtsteffaniak/filebrowser) |
| **Manga** | 4567 (http) | [Suwayomi-next](https://github.com/576576/Suwayomi-next) (server Rust, sumber manga lewat sandbox Java kecil) |

Repo ini menggabungkan HomeSuite dan TubeHaus Server for Windows. `HomeSuite-Server.exe` adalah
launcher dan web server dalam Rust (`launcher/`): https dengan sertifikat lokal sendiri (memakai CA yang
sama dengan versi lama, jadi perangkat yang sudah memasangnya tidak perlu memasang ulang), proxy,
rute TubeHaus, dan pengawas proses (Windows Job Object: menutup launcher menutup semua app).

Supaya ringan:
- App berat menyala saat dibuka dan mati sendiri bila lama tidak dipakai; Chat/WhatsApp selalu menyala.
- Satu runtime JavaScript (bun) untuk mesin pencari, SABR TubeHaus, dan tantangan yt-dlp; tanpa deno.
- yt-dlp berjalan dengan Python bawaan (`python -m yt_dlp`), bukan yt-dlp.exe dengan Python kedua.
- Java untuk Manga dipangkas dengan jlink.
- Satu web server, satu sertifikat, satu Python, satu halaman awal; file web dikompres sekali saja.
- Update hanya mengunduh komponen yang berubah (`components.json` + `component-*.zip` di tiap Release).
- Portabel: setiap app mendapat HOME/AppData/TEMP sendiri di `data\home\<app>`, tidak ada yang ditulis ke C:\Users.

Backup harian otomatis (plus tombol dan `Backup.cmd`/`Restore.cmd`) mencakup semua data.
Panduan lengkap: [`docs/BACA-SAYA.txt`](docs/BACA-SAYA.txt). Dari TubeHaus Server lama:
`HomeSuite-Server.exe --import-tubehaus <folder TubeHaus>`.

## Chat bergaya WhatsApp

Perubahan pada Cinny ada di [`patches/cinny/homesuite.patch`](patches/cinny/homesuite.patch), diterapkan
saat build di atas versi di `UPSTREAM.env`:

- Satu daftar chat (pribadi dan grup) seperti WhatsApp: avatar bulat, pesan terakhir, jam, badge hijau
  belum dibaca, sedang mengetik, ikon bisu dan sematan.
- Kotak cari: nama chat, **kontak** (direktori pengguna), dan **isi pesan** (pencarian server) sekaligus.
- Filter Semua / Belum dibaca / Disematkan / Grup.
- **Sematkan** chat (tag `m.favourite`, ikut terbaca di app Matrix lain) dan **Arsipkan** (tag
  `u.archived`, dengan baris "Diarsipkan" di atas daftar). Lewat klik kanan, tombol panah, atau tekan lama di HP.
- Bubble: pesan sendiri di kanan (hijau), lawan bicara di kiri, nama pengirim di dalam bubble untuk grup,
  jam di pojok bubble, wallpaper bermotif.
- Tema "Hijau (terang)" dan "Hijau (gelap)", mengikuti mode gelap sistem.
- Offline: file app disimpan service worker saat pertama dibuka; chat yang sudah dimuat tetap terbaca
  dari IndexedDB.

Panggilan: panggilan WhatsApp tidak bisa diteruskan oleh bridge mana pun (WhatsApp tidak membuka
panggilan untuk perangkat tertaut pihak ketiga). Panggilan antar akun Matrix (Element Call + LiveKit)
belum disertakan.

## Build

Versi Linux (`HomeSuite-Server-linux-x64.tar.gz`) dibangun otomatis sesudah Windows dan ditambahkan ke rilis yang sama.
Di Linux, Python 3 + yt-dlp diambil dari sistem (`pip install yt-dlp`); ffmpeg sudah ikut.

GitHub Actions (`.github/workflows/build.yml`) membangun semuanya: Cinny + patch dan newoffice di Linux,
lalu di runner Windows launcher Rust, Tuwunel dan Redlib (Rust), mautrix-whatsapp dan yarr (Go),
degoog (Bun). `build/build.py` merakit folder (ditambah unduhan rilis: Bun, PdfCraft, TubeHaus,
Python + yt-dlp, ffmpeg, FileBrowser, Suwayomi-next, MinGit), lalu semua app diuji jalan: https tiap
app, app yang menyala saat dibuka, daftar akun chat dan bot WhatsApp, konversi pemutar, backup saat
berjalan dan restore, dan tidak ada proses tersisa setelah launcher dimatikan. `build/components.py`
memecah folder menjadi komponen update. Angka baru di `RELEASE_VERSION` membuat Release berisi zip
lengkap, zip lite (tanpa Manga), dan komponen update.

Lisensi: lihat `docs/licenses/NOTICES.txt`. Cinny, newoffice, degoog, TubeHaus, Redlib, dan
mautrix-whatsapp berlisensi AGPL-3.0; sumber dan perubahan HomeSuite ada di repo ini.
