**Update dari 0.14.3 sekitar 37 MB**: hanya launcher dan halaman VH Chat yang berubah. Di 1 Mbps itu sekitar 5 menit, dan dilanjutkan kalau terputus. Dari versi sebelum 0.14.3 lebih besar.

### Lebih cepat dan hemat data

- **Foto dari HP baru sekarang ikut dikecilkan.** Foto berwarna Display P3 (iPhone dan banyak HP Android) sebelumnya dikirim dalam ukuran asli, sering beberapa MB. Sekarang dikirim sebagai AVIF seperti foto lain, dan warna P3-nya tetap. Browser lama tanpa AVIF tetap mendapat foto aslinya.
- **VH Chat tidak lagi memutus sambungan terlalu cepat.** Saat HP dibuka lagi, VH Chat hanya memberi server 0,9 detik untuk menjawab, lalu menyambung ulang dari awal. Di internet lambat itu sering terjadi percuma. Sekarang 2,5 detik.

### VH AI

- **Pencarian dokumen berbahasa Indonesia lebih tepat.** Pencarian berdasarkan makna sekarang juga bekerja dari pertanyaan Indonesia ke dokumen Indonesia, tidak hanya antarbahasa. Jawaban masuk lima potongan teratas pada 95,9% pertanyaan (sebelumnya 92,7%) di satu kumpulan soal dan 93,9% (sebelumnya 91,8%) di kumpulan lain. Kalau jawabannya hanya ada dalam bahasa Inggris, hasilnya turun sedikit: 70,2% dari 72,0%.
- **Tulis *stop* sekarang juga menghentikan ringkasan dokumen dan berita.** Sebelumnya ringkasan dokumen panjang berjalan sampai selesai.
- **Keterangan SEA-LION v5 E2B dibetulkan.** Kemampuannya setara Gemma 4 E2B untuk mengerjakan permintaan, bukan lebih baik, dan sedikit kurang teliti mencatat dari chat.
- **Kalau mesin AI berhenti saat mencari setelan tercepat, catatannya disimpan** di `asisten-mesin.gagal.log` supaya penyebabnya bisa dicari.
- **Petunjuk untuk model dipersingkat.** Kalimat yang mengingatkan model bahwa isi web, chat, dan email adalah data, bukan perintah, sudah tidak ada. Persetujuan sebelum mengirim pesan atau menekan tombol penting tetap berlaku.

### Keamanan

- **Backup hanya bisa dimulai dari PC server.** Sebelumnya perangkat lain di Tailscale juga bisa memulainya lewat alamat HTTPS Tailscale.
