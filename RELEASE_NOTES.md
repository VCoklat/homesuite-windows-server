### Manga

- **Perpustakaan dari 0.13.0 sekarang benar-benar terbawa:** judul, kategori, dan bab yang sudah dibaca. Di 0.14.0 yang dimuat adalah cadangan kosong buatan Koma sendiri, bukan cadangan dari server manga yang lama.
- **Kalau Anda sudah memakai 0.14.0,** cukup perbarui: isi yang lama dimuat sendiri saat pertama menyala. Datanya tidak pernah dihapus.
- **Manga menyala bersama aplikasi lain,** tidak lagi menunggu giliran terakhir.

### Lebih hemat data

- **Pembaruan yang terputus dilanjutkan,** juga setelah VH Suite ditutup. Sebelumnya bagian yang sedang diunduh mengulang dari nol. Ini berlaku mulai pembaruan sesudah versi ini.
- **VH Pemutar di luar rumah memakai 480p** dan suara 64 kbps, supaya muat di 1 Mbps. Di rumah kualitasnya tetap penuh.
- **Perangkat yang meminta hemat data dilayani hemat,** juga di rumah: browser dengan mode hemat data, dan VH Wrappli saat koneksinya berbayar atau lambat. Gambar dan halaman manga dikecilkan, dan salinan offline Office menunggu.
- **File halaman sekitar 7-10% lebih kecil** saat dikirim (diukur pada skrip VH Office).
- **Halaman web yang dibaca VH AI** diunduh dalam bentuk terkompresi.

### Lebih ringan di PC

- **Mesin AI ditutup setelah 20 menit menganggur,** supaya kartu grafisnya bisa beristirahat. Pertanyaan berikutnya menyalakannya lagi dengan sendirinya.
- **Mesin NVIDIA untuk kartu lama membaca dalam potongan lebih besar.** Batas yang dulu dibuat untuk Vulkan tidak lagi berlaku untuknya.
- **Browser tersembunyi VH AI tidak memakai kartu grafis.**
- **VH Tube tidak lagi menghitung ulang kata sandi** untuk setiap gambar dan skrip.
- **VH Pemutar berhenti mengonversi** kalau videonya tidak lagi ditonton, dan tidak memeriksa file yang sama berulang kali.
- **Layanan chat, RSS, dan File** merapikan memorinya lebih awal.

### VH Office

- **Office Ringan dihapus.** Semua dokumen dibuka di VH Office. Alamat lamanya mengantar ke sana, dan dokumen yang belum sempat disimpan di Office Ringan ikut terbuka.
- **Pengubah dokumennya selalu yang terbaru.** Alamat berkasnya dulu selalu sama, sehingga browser bisa memakai versi lama sampai setahun setelah pembaruan.

Fitur baru selebihnya ada di catatan [0.14.0](https://github.com/VCoklat/homesuite-windows-server/releases/tag/v0.14.0).
