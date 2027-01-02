**Update dari 0.14.5 kira-kira 50 MB** (launcher, halaman VH Chat, TubeHaus, dan RSS), dan ini yang terakhir sebesar itu untuk perubahan seperti ini.

### Update jauh lebih kecil

- **Mulai dari versi ini, yang diunduh hanya selisihnya.** Untuk perubahan sebanyak versi ini, selisihnya 2,6 MB, bukan 50 MB. Di sinyal 1 Mbps, itu sekitar 20 detik, bukan 7 menit. Hasilnya dicocokkan dengan sidik rilisnya; kalau tidak cocok, bagian itu diunduh utuh seperti biasa. Berlaku untuk update sesudah 0.14.6, dari tiga rilis terakhir, di Windows.

### VH Chat

- **Lebih tahan di sinyal lemah.** Sambungan tidak lagi diputus padahal balasannya masih di jalan, dan lebih sedikit chat yang diambil di awal.

### VH Tube dan RSS, dari pembuat aslinya

- **VH Tube:** tampilan TV bisa dipakai penuh dengan remote, video yang sudah dihapus tidak lagi meninggalkan baris kosong di playlist, dan durasi siaran yang sudah selesai tampil lagi di Langganan.
- **RSS:** membuka isi lengkap artikel tetap bekerja untuk tautan yang tidak utuh.

### VH AI

- **Mencari sendiri di internet**, tidak lagi menyuruh Anda mencarinya.
- **Panduan kerja (skill) lebih tepat.** "Kartu ATM saya hilang" tidak lagi dianggap minta gambar, dan "presentasi besok jam berapa" tidak lagi dianggap minta PowerPoint.
- **Dua skill bisa dipakai sekaligus**, misalnya "riset harga kopi lalu buat presentasinya".
- **Skill buatan Anda bisa terpakai otomatis** kalau semua kata di namanya disebut (minimal dua kata), atau dengan baris `cocok:` di SKILL.md.
- **Rumus Excel:** titik koma di dalam teks tidak lagi berubah menjadi koma.

### Lebih aman

- Kode OTP dan kata sandi juga disamarkan saat VH AI mencari lewat Gemini.
- Situs lain yang dibuka di browser PC tidak bisa lagi memulai backup.

### Lebih hemat daya

- Saat laptop memakai baterai, mesin AI berhenti sesudah 5 menit tidak dipakai, dulu 20 menit.
- Pekerjaan latar VH AI memeriksa suhu kartu grafis dulu.
