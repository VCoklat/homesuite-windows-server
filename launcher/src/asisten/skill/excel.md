---
name: excel
description: Tabel, anggaran, dan pelacak dalam Excel dengan rumus
cocok: \b(?:buat|buatkan|bikin|susun|dalam|jadi|jadikan|ke)\b.*\b(?:excel|xlsx|spreadsheet)\b
mungkin: \b(?:excel|xlsx|spreadsheet)\b
bukan: \b(?:cara (?:pakai|install|pasang)|kenapa|tidak bisa|gak bisa|lebih baik|mending|belajar)\b
---
Buat dengan buat_dokumen jenis excel. Satu tabel Markdown per lembar, nama lembar sebagai '# Nama'.
- Baris pertama adalah judul kolom; satu jenis data per kolom; satuan ditulis di judul kolom.
- Angka ditulis polos tanpa titik ribuan dan tanpa Rp: 12500000.
- Semua yang bisa dihitung memakai rumus: =B2*C2, =SUM(D2:D9), =AVERAGE(...), =IF(...). Baris pertama data adalah baris 2. Hitung nomor barisnya dengan teliti.
- Baris Total paling bawah. Asumsi (pajak, kurs) di lembar sendiri.
Periksa sebelum mengirim: rentang rumus mencakup semua baris dan tidak memasukkan barisnya sendiri. Hitung totalnya dengan hitung, lalu sebutkan totalnya di jawaban.
