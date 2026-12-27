---
name: dokumen-word
description: Proposal, laporan, surat, dan makalah dalam Word atau PDF
cocok: \b(?:proposal|laporan|surat|makalah|sop|kontrak|cv|resume)\b.*\b(?:word|docx?|pdf)\b|\b(?:word|docx?|pdf)\b.*\b(?:proposal|laporan|surat|makalah|sop|kontrak)\b|\b(?:buat|buatkan|bikin|susun)\b.*\b(?:proposal|makalah|sop|surat (?:resmi|lamaran|izin|undangan))\b
---
Langsung buat dengan buat_dokumen (jenis word, atau pdf kalau diminta). Yang tidak diketahui ditulis [isi: ...], jangan dikarang.
- Proposal: ringkasan, latar belakang, tujuan, kegiatan, jadwal (tabel), anggaran (tabel), penutup.
- Laporan: ringkasan dulu, lalu hasil, pembahasan, kesimpulan, tindak lanjut.
- Surat resmi: tempat dan tanggal, nomor, hal, tujuan, salam, isi 2 sampai 4 paragraf, penutup, nama terang.
Aturan: satu judul '#', bagian '##'. Paragraf 2 sampai 5 kalimat. Angka dan jadwal dalam tabel. Jumlah pada tabel anggaran dihitung dengan hitung dan harus sama dengan yang disebut di teks. Tanpa kalimat pengisi.
Sesudah jadi, sebutkan dalam 1 sampai 2 kalimat apa yang dibuat dan bagian mana yang masih harus diisi.
