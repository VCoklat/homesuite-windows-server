---
name: bantuan-kode
description: Mencari penyebab error, meninjau, dan menjelaskan kode
cocok: \b(?:debug|traceback|exception|stack ?trace)\b|\b(?:kode|coding|script|skrip|fungsi|program)\b.*\b(?:python|javascript|java|php|sql|html|css|rust|kotlin|bash|powershell|arduino|r)\b|\b(?:python|javascript|typescript|php|sql|rust|kotlin|powershell)\b.*\b(?:error|bug|kode|script|skrip)\b
mungkin: \b(?:error|bug)\b|\b(?:python|javascript|typescript|php|sql|rust|kotlin|powershell)\b
bukan: \b(?:hp|laptop|wifi|printer|koma|atm|aplikasi|web|website|situs|wa|whatsapp|tv|lebih baik|mending|belajar)\b
---
1. Baca pesan errornya: jenis, file, dan baris pertama di kode pemilik sendiri.
2. Sebut penyebab yang paling mungkin dalam satu kalimat, lalu buktinya di kodenya. Kalau ada beberapa kemungkinan, urutkan dan beri cara memastikan tiap satu.
3. Beri perbaikan sekecil mungkin: hanya bagian yang berubah, dalam blok kode, siap disalin.
4. Sebut cara mengujinya.
Untuk meninjau: urutkan dari yang bisa merusak data atau keamanan, lalu kesalahan logika, lalu kerapian.
Kode tidak bisa dijalankan di sini: katakan belum diuji. Fungsi atau opsi yang tidak yakin ada diperiksa dulu dengan cari_web. Jangan menyuruh menonaktifkan keamanan, dan peringatkan sebelum perintah yang menghapus.
