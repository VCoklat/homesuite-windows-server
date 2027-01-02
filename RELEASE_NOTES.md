### VH AI: Lebih cepat di kartu NVIDIA lama dan pindah percakapan lebih ringan

- **Mesin AI diperbarui ke `llama.cpp` `b13915`.** Saat berpindah antar percakapan atau pekerjaan latar (ringkasan, berita, obrolan lain), percakapan sebelumnya kini ikut disimpan ke cache RAM sehingga tidak perlu dibaca ulang dari awal.
- **CUDA untuk kartu NVIDIA Maxwell (`sm_52`, GTX 950–980M / Quadro M) dipercepat saat menebak kata:**
  - Tata letak 1 warp per blok kini juga aktif saat verifikasi penebak kata (`J = 2..5` untuk MTP 1–2 kata dan tebakan dari teks), tidak lagi hanya untuk 1 kata.
  - Perhitungan dot-product 8-bit kini memakai instruksi PTX `vmad` bawaan Maxwell.
  - Pemilihan kata akhir (*sampling*) dijalankan langsung di kartu grafis (`--backend-sampling`), mengurangi beban transfer 262 ribu logits Gemma 4 ke CPU; untuk format JSON terstruktur, `llama.cpp` otomatis kembali ke CPU.
  - Dua patch sementara (`fattn-f16.patch` dan `misaligned.patch`) dihapus karena sudah masuk ke `llama.cpp` resmi.
- **Tebakan dari teks lebih hemat memori kartu di CUDA 4 GB:** batas tebakan dibatasi menjadi 4 kata (dari 8) pada kartu CUDA kecil agar tidak kehabisan VRAM saat verifikasi.
- **Cache percakapan di RAM lebih lega di PC ber-RAM besar:** batas atas `--cache-ram` naik ke 4 GB pada PC dengan RAM 24 GB ke atas (dipakai seperlunya dan dilepas lagi saat mesin tidur).

**Yang sudah memakai CUDA di 0.14.7:** cukup perbarui VH Suite, lalu buka **VH AI → AI di laptop ini** dan jalankan pembaruan mesin CUDA (hanya mengunduh berkas mesin kecil `ggml-cuda`, runtime NVIDIA 373 MB tidak perlu diunduh ulang) lalu tekan **Cari setelan tercepat**.
