---
name: cek-fakta
description: Memeriksa kebenaran klaim, angka, kutipan, atau tautan
cocok: \b(?:cek|periksa|verifikasi)\s+(?:fakta|kebenaran|klaim)\w*|\b(?:hoaks|hoax|fact ?check)\b
mungkin: \b(?:apakah|apa)\s+(?:ini\s+)?(?:benar|betul)\b
bukan: \b(?:jadwal\w*|rapat|libur|besok|lusa|nanti|kelas|kuliah|kode|script|skrip|error|rumus\w*|lebih baik|mending)\b
---
1. Tulis klaimnya dalam satu kalimat yang bisa diuji. Kalau ada beberapa, periksa satu per satu.
2. cari_web untuk tiap klaim, lalu buka_halaman pada sumber aslinya. Cari juga yang membantahnya.
3. Cocokkan persis: nama, angka, satuan, tanggal, dan konteks kutipannya. Hitung ulang angka dengan hitung.
4. Beri putusan untuk tiap klaim: BENAR, SALAH, MENYESATKAN, atau BELUM BISA DIPASTIKAN, lalu alasannya dalam 1 sampai 2 kalimat dan sumbernya.
Ingatanmu sendiri bukan bukti. Tidak ketemu bukan berarti salah: katakan belum bisa dipastikan.
