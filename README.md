# HomeSuite Server untuk Windows

Satu folder portabel (`HomeSuite-Server.exe`) yang menjalankan di PC Windows Anda:

| App | Port | Isi |
|---|---|---|
| Halaman awal | 9400 (http) | link ke semua app, sertifikat untuk HP, panduan |
| **Chat** | 9401 | WhatsApp di server sendiri: [Cinny](https://github.com/cinnyapp/cinny) dengan tampilan mirip WhatsApp + [Tuwunel](https://github.com/matrix-construct/tuwunel) + [mautrix-whatsapp](https://github.com/mautrix/whatsapp) |
| **Office** | 9402 | [newoffice](https://github.com/InledGroup/newoffice) (ONLYOFFICE di browser) |
| **PDF** | 9403 | [PdfCraft](https://github.com/storytold/pdfcraft) versi web |
| **Cari** | 9404 | [degoog](https://github.com/degoog-org/degoog), mesin pencari gabungan |

Tidak ada port yang bentrok dengan TubeHaus Server (8080, 3010, 3033, 8484, 7070, 8585, 4567, 8090, 8686).
Semua app bisa dipasang sebagai PWA dan dibuka saat offline. Karena itu app dilayani lewat **https**
dengan sertifikat lokal dari Caddy (`tls internal`); tiap perangkat memasang sertifikatnya sekali
(atau pakai Tailscale). Panduan lengkap: [`docs/BACA-SAYA.txt`](docs/BACA-SAYA.txt).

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

GitHub Actions (`.github/workflows/build.yml`) membangun semuanya di runner Windows: Tuwunel (Rust),
mautrix-whatsapp (Go), Cinny + patch (Node), newoffice (pnpm), degoog (Bun), lalu
`build/build.py` merakit folder, PyInstaller membuat `HomeSuite-Server.exe`, dan app diuji jalan
(halaman awal, https tiap app, daftar akun chat, bot WhatsApp, mesin pencari). Angka baru di
`RELEASE_VERSION` membuat Release berisi zip-nya.

Lisensi: lihat `docs/licenses/NOTICES.txt`. Cinny, newoffice, degoog, dan mautrix-whatsapp berlisensi
AGPL-3.0; sumber dan perubahan HomeSuite ada di repo ini.
