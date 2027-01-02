### VH AI: Model lebih pintar & cepat, mode berpikir untuk model cepat, dan pendengaran 2x lebih kencang

- **Model baru di pilihan AI di laptop ini (opsional, diunduh hanya jika dipilih):**
  - **Gemma 4 26B A4B** (`Q4_0` QAT + penebak kata MTP, perlu RAM 16 GB ke atas): kecerdasan kelas 26 miliar parameter yang hanya mengaktifkan 4 miliar per kata. Pada kartu grafis 4 GB, proyektor gambar (`mmproj`) otomatis ditaruh di CPU agar seluruh sisa VRAM dipakai untuk cache *expert* aktif (`--moe-cache-fit`).
  - **Nemotron 3.5 Bolt E4B (Q4_0)** (dengan penebak kata MTP): varian murni `Q4_0` yang muat penuh dan paling kencang di kartu grafis 4 GB (termasuk NVIDIA Maxwell), lebih teliti memakai alat dan mencatat dari chat.
- **Penebak kata MTP kini mengukur hingga 4 kata sekaligus (`Tebakan 2 / 3 / 4 kata`):** `Cari setelan tercepat` menguji langkah demi langkah (2, 3, lalu 4 kata) dan berhenti otomatis begitu tidak lebih cepat. Untuk Nemotron, `Ingatan 8 bit` (KV cache) kini diuji lebih dulu sebelum menaikkan jumlah tebakan agar VRAM 4 GB lega.
- **Optimasi model MoE (Gemma 4 26B A4B & Qwen4 35B A3B):**
  - Setelan MoE (`tebak`, `polos`, `bagi`, `bagi-polos`, `cache`) kini ikut diukur ulang khusus untuk CUDA, tidak hanya menumpang hasil Vulkan.
  - Penebak kata MTP pada MoE memakai ambang keyakinan (`--spec-draft-p-min 0.5`) agar tebakan meleset tidak membebani bacaan *expert* dari RAM.
  - `--backend-sampling` kini juga aktif untuk model MoE di CUDA, dan `Tebakan dari teks` konservatif (maksimal 4 kata) ikut diukur.
- **Mode *Berpikir dulu* aktif otomatis untuk model cepat saat laptop dicas:** selain model E2B, model mana pun yang menulis **≥ 35 token/detik** di laptop Anda kini ikut menimbang sebentar sebelum menjawab saat dicas (otomatis mati saat memakai baterai agar tetap hemat daya; tetap bisa dimatikan lewat sakelar **Berpikir dulu**).
- **Pendengaran (`Qwen3-ASR 1.7B`) beralih ke format 4-bit (`Q4_0`) dengan encoder audio tetap `Q8_0`:** ukuran unduhan turun hampir 1 GB (2,5 GB → 1,6 GB), pemakaian RAM lebih hemat ~1 GB, dan transkripsi pesan suara/video di CPU hampir **2x lebih cepat**. Pengguna lama cukup klik **Unduh** sekali di bagian **Pendengaran** (hanya 1,2 GB karena `mmproj` lama tetap dipakai, dan berkas 8-bit lama otomatis dihapus).

**Catatan untuk pengguna CUDA 0.14.8:** mesin CUDA tidak berubah — tidak perlu mengunduh ulang mesin maupun runtime CUDA. Cukup perbarui VH Suite, lalu tekan **Cari setelan tercepat** pada model yang Anda pakai untuk menguji `Tebakan 3–4 kata`.
