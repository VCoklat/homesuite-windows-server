**Update ke versi ini sekitar 158 MB, sekali saja**, karena cara penyimpanan Office dan beberapa bagian lain berubah. Di 1 Mbps itu sekitar 21 menit, dan dilanjutkan kalau terputus. Update sesudahnya jauh lebih kecil.

### Lebih hemat data dan disk

- **Update hanya mengunduh bagian yang benar-benar berubah.** Sebelumnya mesin AI, pencarian, TubeHaus, yt-dlp, dan File ikut terunduh di setiap versi walaupun isinya sama: 82 MB untuk 0.14.2. Update kecil sekarang sekitar 10 MB.
- **Office berkurang dari 349 MB menjadi 81 MB di disk**, dan tidak lagi membuat salinan kedua sesudah setiap update. Pekerjaan itu dulu memakan beberapa menit prosesor pada start pertama. Word, Excel, dan PowerPoint tetap sama.
- **23 font besar yang jarang dipakai** (antara lain Korea, Jepang, Tibet, dan kaligrafi Mandarin) diunduh sekali saat sebuah dokumen memerlukannya, lalu disimpan. Tanpa internet, dokumennya tetap terbuka dengan font pengganti.
- **Paket lengkap berkurang sekitar 93 MB.**

### Lebih ringan

- **File tidak lagi membongkar dirinya ke memori** setiap kali dinyalakan. Windows sekarang bisa melepas bagian yang tidak dipakai.

### VH Chat

- **Mencari tidak lagi menahan orang lain.** Catatan 0.14.2 menyebut ini sudah beres, ternyata belum. Pada uji dengan sejuta pesan, orang lain dulu menunggu sampai 372 milidetik, sekarang paling lama 9 milidetik.

### VH AI

- **CUDA untuk kartu NVIDIA lama:** perbaikan untuk kesalahan di llama.cpp yang dapat mematikan mesin AI di tengah jawaban. Karena mesinnya baru, buka Pengaturan, lalu tekan **Unduh dan ukur** di "Percepat kartu NVIDIA lama ini". Yang diunduh sekitar 60 MB. Sampai itu dilakukan, AI-nya memakai Vulkan.
- **Pemilihan CUDA atau Vulkan lebih tepat.** Kecepatan menulis sekarang dihitung lebih besar daripada kecepatan membaca, karena sebagian besar obrolan sudah diingat mesinnya.
- **Kalau sebuah percobaan kecepatan gagal, sebabnya ditampilkan**, bukan hanya "sambungan terputus".
- **Model baru yang bisa dipilih: SEA-LION v5 E2B** (4,4 GB), Gemma 4 E2B yang dilatih lagi oleh AI Singapore untuk bahasa Indonesia. Di uji kami ia menyelesaikan 30 dan 32 dari 32 permintaan; Gemma 4 E2B 27. Mencatat dari chat sedikit kurang teliti: 35 dan 36 dari 41, Gemma 41.
- **Gemma 4 E2B langsung mencari** di chat, catatan, atau web saat pertanyaannya jelas memerlukan itu. Sebelumnya ia sering menjawab dulu, lalu disuruh mencari.
- **"Rapat minggu lalu bahas apa?"** sekarang dicari di chat.
- **Jawaban cuaca yang benar tidak lagi ditolak.** "28 derajat Celsius" dulu dikira nama yang dikarang.

Perubahan besar sebelumnya ada di catatan [0.14.2](https://github.com/VCoklat/homesuite-windows-server/releases/tag/v0.14.2).
