**Update dari 0.14.6 hanya selisih launcher-nya**, sekitar 2 MB.

### VH AI: Gemma 4 E4B

- **Lebih hemat RAM dan disk, sekitar 430 MB.** Bagian yang melihat gambar diperkecil dari 990 MB menjadi 560 MB. Ini dikerjakan di PC Anda dari berkas yang sudah ada, sekali saja saat model dinyalakan, tanpa unduhan baru. Kecepatan menulis tetap sama.
- **CUDA untuk kartu NVIDIA lama dicoba lebih jauh** (GTX 750 sampai 980M). Sebelumnya Gemma E4B membaca sangat cepat dengan CUDA tetapi menulis lebih lambat, karena modelnya hampir tidak muat di kartu 4 GB. Sekarang VH AI mencoba melonggarkannya satu per satu:
  1. memakai memori kartu sedikit lebih penuh,
  2. tanpa model kecil penebak kata,
  3. percakapan lebih pendek (8 ribu token, biasanya 16 ribu), hanya kalau jelas lebih cepat.

  Setiap cara diukur di laptop Anda dan dipakai hanya kalau lebih cepat dan hitungannya tetap benar. Kalau tidak ada yang lebih cepat, atau mesinnya berhenti sendiri, VH AI kembali ke Vulkan.

**Cara mencobanya:** buka VH AI, lalu cari bagian **AI di laptop ini**. Tekan **Unduh dan ukur** di "Percepat kartu NVIDIA lama ini", atau **Cari setelan tercepat** kalau mesin CUDA-nya sudah ada. Bisa belasan menit. Angkanya ada di "Hasil ukur terakhir di laptop ini".

### Lebih cepat dan lebih hemat

- **Menyala lebih cepat di Windows, sampai sekitar 3 detik.** VH Suite memeriksa apakah port tiap aplikasi kosong. Di Windows, setiap pemeriksaan port kosong memakan 0,4 detik; sekarang langsung terjawab.
- **Mesin pengenal pesan suara berhenti sepenuhnya** sesudah lama tidak dipakai. Dulu hanya tidur.
- **Gambar yang sudah ada di HP** tidak lagi dibaca ulang atau dibuat ulang di laptop.
- **Mengirim foto dan berkas dari luar rumah** lebih lancar saat jaraknya jauh.

### Lebih aman

- Kode OTP dan kata sandi kini juga disamarkan di perintah alat dan pencarian web yang dikirim ke AI online, tidak hanya di isi pesannya.
