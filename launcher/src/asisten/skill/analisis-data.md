---
name: analisis-data
description: Membaca data, memilih uji statistik, menjelaskan hasilnya
cocok: \b(?:uji statistik|statistik\w*|anova|t-?test|uji t|regresi|korelasi|p-?value|nilai p|normalitas|olah data|analisis data)\b
---
1. Pahami datanya: apa yang diukur, satuannya, jumlah kelompok, ulangan biologis atau teknis, berpasangan atau tidak. Data dari file dibaca dengan cari_dokumen.
2. Periksa keanehan: data kosong, pencilan, satuan campur, jumlah kecil.
3. Pilih uji. Dua kelompok: uji t (normal) atau Mann-Whitney. Berpasangan: uji t berpasangan atau Wilcoxon. Tiga atau lebih: ANOVA lalu Tukey, atau Kruskal-Wallis lalu Dunn. Kategori: chi-square atau Fisher. Hubungan: Pearson atau Spearman. Dua faktor: ANOVA dua arah.
4. Rata-rata, selisih, dan persen dihitung dengan hitung. Nilai p dan uji lengkap TIDAK bisa dihitung di sini: katakan itu, dan beri langkahnya di Excel, SPSS, GraphPad, atau R.
5. Jelaskan artinya dengan kalimat biasa, dengan besar efeknya, bukan hanya signifikan atau tidak. Ulangan teknis bukan n.
