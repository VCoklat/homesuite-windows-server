**Ini versi uji.** Dipasang di folder sendiri, di samping 0.13.0, dan tidak ditawarkan sebagai pembaruan 0.13.0. Data dan cadangan 0.13.0 tidak disentuh.

### Cara mencoba

1. Di 0.13.0, buat cadangan dari halaman awal, lalu tutup VH Suite. Kedua versi memakai alamat yang sama, jadi hanya satu yang bisa berjalan.
2. Ekstrak versi ini ke folder baru, jalankan, lalu pulihkan cadangan tadi.
3. Tautkan WhatsApp sekali lagi. Versi ini menjadi perangkat tertaut sendiri, supaya kuncinya tidak bentrok dengan 0.13.0.

### Chat tanpa server Matrix

- **Server chat yang besar diganti penyimpan chat buatan sendiri** di dalam program VH Suite. Dalam uji yang sama ia memakai 15 MB RAM, sebelumnya 146 MB, dan satu pesan selesai disimpan sepuluh kali lebih cepat.
- **Tampilan dan fitur chat tetap sama:** WhatsApp, Instagram, email, telepon, video call, dan VH AI.
- **Riwayat chat ikut pindah** dari 0.13.0: ruang chat, pesan, sematan, tanda baca, foto, dan berkas yang pernah dimuat halaman Chat. Anda tetap masuk tanpa kata sandi baru.
- Akun chat orang lain di server yang sama perlu didaftarkan ulang dengan nama yang sama.

### Dokumen ringan

- **Word, Excel, PowerPoint, dan CSV langsung terbuka** di aplikasi sekitar 140 KB, bukan 70 MB. Berkas dari halaman awal dan Desktop dibuka di sini.
- **Yang bisa diubah:** teks dan huruf tebal/miring/garis bawah, isi sel dan rumus, teks slide dan tabelnya. Slide bisa digandakan, dipindah, dihapus, dan ditampilkan selayar penuh.
- **Bagian yang tidak ditampilkan tidak hilang** saat disimpan, misalnya bagan, animasi, dan catatan pembicara. Untuk mengubahnya, tekan **Lengkap**; VH Office lengkap tetap ada.

### VH AI

- **Pencari makna baru:** jawaban yang benar ada di urutan pertama pada 83% pertanyaan uji bahasa Indonesia, sebelumnya 64%, dan unduhannya 76 MB. Model lama dihapus sendiri setelah yang baru bekerja.
- **Mengingat jalan pikirannya di antara langkah** saat memakai beberapa alat berturut-turut, tidak memikirkan semuanya dari awal lagi.
- **Nemotron versi kecil** bisa dipilih di daftar model: hampir seteliti yang besar, dengan berkas utama 4,5 GB, bukan 5,1 GB.
- **Tugas latar menunggu** saat kartu grafis terlalu panas (84 derajat ke atas).
- **Kode OTP, kata sandi, dan kunci disamarkan** sebelum teks dikirim ke AI online.
- **Unduhan Qwen4 35B diperbaiki:** alamat berkasnya berubah di pembuatnya, sehingga gagal di 0.13.0.

### Lebih ringan

- **Manga memakai Koma**, tanpa Java: memorinya sekitar sepersepuluh. Pustaka lama ikut pindah.
- **FFmpeg kecil buatan sendiri**, dan pemutar TubeHaus tidak lagi membuka Chrome tersembunyi.
- **Desktop dan halaman awal beristirahat** saat tidak terlihat. Jendela Desktop bisa ditempel ke sisi layar.
- **Pencarian Google** lewat Startpage kalau Google menolak langsung.
