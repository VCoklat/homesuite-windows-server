# Catatan untuk siapa pun (atau AI mana pun) yang mengaudit atau mengubah VH Suite

Ini keputusan pemilik dan hal yang sudah diperiksa. Jangan disarankan ulang kecuali ada bukti baru.

## Keputusan pemilik
- **Semua aplikasi menyala sejak awal dan tetap menyala.** Bukan bug dan bukan sisa kode: jangan dijadikan lazy start, jangan dimatikan saat sepi.
- **WhatsApp dan Instagram di `main` tetap memakai jembatan Go** (mautrix-whatsapp, mautrix-meta). Versi Rust (`whatsapp-rust`, `grammers`) hanya dikembangkan di cabang `coba-wa-rust` dan tidak digabung ke `main` selama Instagram belum bisa di Rust. Email sudah Rust (`launcher/src/email`).
- Setiap build harus sama hemat atau lebih hemat dari sebelumnya (CPU, baterai, RAM, data, tetap lancar di 1 Mbps). Kalau lebih boros, beri tahu pemilik sebelum build.
- Hanya newoffice yang penuh; tidak ada Office ringan, tidak ada paket Lite.

## Setiap kali memperbarui komponen
- Jalankan `python3 build/cek_qinstagram.py` (juga jalan sendiri di tiap build, hasilnya di ringkasan run). Ia melihat apakah penerima pesan langsung di pustaka Instagram `qinstagram` masih kosong (`NotImplemented`). Kalau sudah terisi: beri tahu pemilik, lalu coba di `coba-wa-rust`.

## Klaim audit yang sudah diperiksa
- **"Qwen3-ASR (`ears`) bocor 2,5 GB selamanya": berlebihan.** Modelnya tidur dan melepas memori setelah 5 menit tidak dipakai (`--sleep-idle-seconds 300`, engine.rs). Sejak 0.14.7 prosesnya juga berhenti penuh (`ears.rest()`).
- **KV cache 8 bit untuk Gemma: jangan.** Uji sendiri (build/asisten/uji.txt): tugas yang benar turun. Untuk Nemotron tidak apa-apa.
- **mmproj Q8 milik Nemotron tidak boleh dipakai untuk Gemma:** `mm.input_projection.weight` berbeda. Gemma E4B dibuat 8 bit dari berkasnya sendiri (`eyes.rs`). Model lain diuji dulu satu per satu.
- **Jendela HTTP/2 server** hanya memengaruhi kiriman ke server, bukan unduhan.
- **ferrous-llm:** belum mendukung Gemma 4, gambar, dan kartu Maxwell (GTX 980M).
- **cellbridge, MindRoom, Bragnan:** ambil idenya saja, jangan dibundel (.NET, PostgreSQL, Python).
- **Koel on-device-tts:** belum ada suara Indonesia.
