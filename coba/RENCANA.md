# Cabang `coba-wa-rust`

WhatsApp dan Telegram dengan Rust dikembangkan di sini. Tidak digabung ke `main` selama Instagram belum bisa di Rust (`python3 build/cek_qinstagram.py`).

Hasil uji pertama, 2 Januari 2027: `wa-rust` 6 MB RAM, mautrix-whatsapp 15,6 MB; pesan terkirim dan diterima. Telepon belum bisa dinilai: PC-nya dipakai lewat RDP, jadi tidak ada mikrofon.

Yang masih kurang dibanding mautrix-whatsapp:
1. bicara dengan server chat VH Suite (ruang, pengirim, foto profil, riwayat)
2. foto, suara, berkas, stiker, balasan, reaksi, ubah dan hapus pesan, tanda dibaca
3. telepon dan video call lewat browser, termasuk grup (sekarang hanya lewat mikrofon PC)
4. pindah dari tautan yang lama tanpa pesan ganda
