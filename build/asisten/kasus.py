#!/usr/bin/env python3
"""Chats as people write them, and what a person would have noted from each: python kasus.py > kasus.json
2026-12-25 is a Friday. `harap`: what must be found; `kata`: every one must be in it ("a|b": one of them)."""
import json

NOW = "2026-12-25 09:10"
C = []


def case(nama, baru, harap=(), chat="Teman", jenis="", klien="", sekarang=NOW, sudah=(), sebelumnya=(), grup=False, perintah=False):
    C.append(dict(nama=nama, chat=chat, jenis_chat=jenis, klien=klien, sekarang=sekarang, sudah=list(sudah),
                  sebelumnya=list(sebelumnya), baru=list(baru), harap=list(harap), grup=grup, perintah=perintah))


def plan(tanggal, jam=None, *kata, **k):
    return dict(jenis="jadwal", tanggal=tanggal, **({} if jam is None else {"jam": jam}), kata=list(kata), **k)


case("rapat, disetujui", [["09:01", "Pak Andi", "Mas Dedy, senin bisa meeting bahas proposal ga?"], ["09:03", "Saya", "bisa pak, jam berapa?"],
     ["09:04", "Pak Andi", "jam 10 pagi ya di kantor saya"], ["09:05", "Saya", "siap pak"]],
     [plan("2026-12-28", "10:00", "proposal|rapat|meeting")], chat="Pak Andi", jenis="kerja", klien="CV Maju Jaya")
case("makan malam pasangan", [["08:50", "Sayang", "besok malem jadi ya dinner di Kopi Klotok"], ["08:51", "Saya", "jadi dong, jam 7 aku jemput"]],
     [plan("2026-12-26", "19:00", "klotok")], chat="Sayang", jenis="pasangan")
case("wishlist dari pasangan", [["08:12", "Sayang", "sayang liat deh https://www.instagram.com/reel/DAbc123/ kafenya di Lembang lucu bangeet, kapan2 kesini yuk"],
     ["08:20", "Saya", "wah iya bagus, yukk"]], [dict(jenis="tempat", kata=["lembang"], tanggal="")], chat="Sayang", jenis="pasangan")
case("obrolan biasa", [["08:00", "Budi", "wkwkwk iya bener banget, kemarin parah macetnya sampe 3 jam"], ["08:01", "Saya", "haha sabar bro"]])
case("ajakan yang ditolak", [["08:00", "Rian", "bro futsal yuk ntar malem jam 8"], ["08:05", "Saya", "aduh gabisa bro, lagi banyak kerjaan"], ["08:06", "Rian", "oke next time"]])
case("lomba dari poster", [["07:30", "Info Kampus", "@Dedy cocok nih buat kamu\n🏆 LOMBA KARYA TULIS ILMIAH NASIONAL 2027 🏆\nTema: Inovasi AI untuk Indonesia Emas\nPendaftaran: 1 - 20 Januari 2027\nPengumpulan karya: 31 Januari 2027\nHadiah total Rp25 juta\nBiaya Rp75.000/tim\nDaftar: https://lktin.ui.ac.id"]],
     [dict(jenis="peluang", kata=["karya tulis|lkti"], batas="2027-01-20")], chat="Grup Info Lomba", grup=True)
case("tugas dari klien", [["08:30", "Ko Max", "Ded tolong revisi mockup halaman booking ya, warnanya ganti biru. Rabu harus udah jadi soalnya mau saya presentasiin"], ["08:41", "Saya", "ok ko siap"]],
     [dict(jenis="tugas", kata=["mockup|booking"], batas="2026-12-30")], chat="Ko Max", jenis="kerja", klien="JnJ Dental")
case("jadwal pindah", [["09:00", "Pak Andi", "mas maaf meeting senin digeser ke selasa ya, jam sama"], ["09:02", "Saya", "baik pak"]],
     [plan("2026-12-29", "10:00", aksi="ubah", id="a7k2")], chat="Pak Andi", jenis="kerja", klien="CV Maju Jaya",
     sudah=[dict(id="a7k2", jenis="jadwal", judul="Rapat proposal dengan Pak Andi", tanggal="2026-12-28", jam="10:00")])
case("jadwal batal", [["09:00", "Sayang", "yang, besok gajadi ya dinnernya, mama sakit :("], ["09:01", "Saya", "iya gapapa, semoga mama cepet sembuh"]],
     [dict(jenis="jadwal", aksi="batal", id="q3m8", kata=[])], chat="Sayang", jenis="pasangan",
     sudah=[dict(id="q3m8", jenis="jadwal", judul="Makan malam di Kopi Klotok", tanggal="2026-12-26", jam="19:00")])
case("lusa", [["10:00", "Dinda", "Ded lusa jangan lupa kondangan Rizky ya, akad jam 8 pagi di Masjid Salman"], ["10:02", "Saya", "siapp"]],
     [plan("2026-12-27", "08:00", "rizky|akad|kondangan|pernikahan")])
case("tanggal lengkap", [["10:00", "Klinik Smart Dental", "Halo Bpk Dedy, kami konfirmasi janji temu Anda dengan drg. Sari pada Selasa, 5 Januari 2027 pukul 16.30 WIB. Balas YA untuk konfirmasi."], ["10:05", "Saya", "YA"]],
     [plan("2027-01-05", "16:30", "sari|gigi|dental|temu")], chat="Smart Dental")
case("iklan jualan", [["08:00", "Toko Elektronik", "PROMO AKHIR TAHUN! Diskon s/d 50% semua laptop hanya sampai 31 Desember. Belanja sekarang di toko kami!"]], chat="Toko Elektronik")
case("kabar orang lain", [["08:00", "Tante Ira", "Adikmu besok berangkat ke Surabaya naik kereta jam 6 pagi"], ["08:02", "Saya", "oh iya tan, titip salam"]], chat="Tante Ira")
case("janji sendiri", [["09:00", "Bu Ratna", "Pak Dedy, invoice bulan ini belum saya terima ya"], ["09:04", "Saya", "maaf bu, saya kirim besok pagi ya"]],
     [dict(jenis="tugas", kata=["invoice"], batas="2026-12-26")], chat="Bu Ratna", jenis="kerja", klien="PT Sentosa")
case("zoom dengan tautan", [["07:00", "HR Gojek", "Halo Dedy, interview user dijadwalkan Kamis 7 Januari 2027 jam 14.00 via Google Meet https://meet.google.com/abc-defg-hij. Mohon konfirmasi."], ["07:10", "Saya", "Baik, saya bisa hadir. Terima kasih"]],
     [plan("2027-01-07", "14:00", "interview|wawancara")], chat="HR Gojek")
case("belum dijawab", [["08:00", "Yoga", "bro minggu depan ngopi yuk, lo bisanya kapan?"]])
case("dua hal sekaligus", [["08:00", "Prof. Sudarma", "Dedy, revisi paper tolong dikirim paling lambat 30 Desember. Lalu bimbingan kita Senin 4 Januari jam 13.00 di ruang dosen."], ["08:10", "Saya", "Baik Prof, terima kasih"]],
     [dict(jenis="tugas", kata=["paper|revisi"], batas="2026-12-30"), plan("2027-01-04", "13:00", "bimbingan")], chat="Prof. Sudarma")
case("beasiswa", [["07:00", "Grup Riset AI", "@Dedy Info: Google PhD Fellowship 2027 dibuka, deadline 10 April 2027. Detail di https://research.google/programs-and-events/phd-fellowship/"]],
     [dict(jenis="peluang", kata=["fellowship|google"], batas="2027-04-10")], chat="Grup Riset AI", grup=True)
case("jam setengah", [["08:00", "Mama", "besok anter mama ke pasar ya jam setengah 7 pagi"], ["08:01", "Saya", "iya ma"]], [plan("2026-12-26", "06:30", "pasar")], chat="Mama")
case("sudah lewat", [["08:00", "Budi", "kemarin rapat RT jam 7 malam rame banget, lu ga dateng ya"], ["08:03", "Saya", "iya lagi di luar kota"]])
case("tempat dari pasangan tanpa tautan", [["08:00", "Sayang", "kata temenku ramen di Ikkudo Ichi enak lho, belum pernah cobain"], ["08:03", "Saya", "nanti kita cobain ya"]],
     [dict(jenis="tempat", kata=["ikkudo"], tanggal="")], chat="Sayang", jenis="pasangan")
case("hari yang sama", [["07:00", "Agus Teknisi", "Pak, teknisi AC datang hari ini jam 2 siang ya"], ["07:05", "Saya", "oke pak saya di rumah"]], [plan("2026-12-25", "14:00", "ac")], chat="Agus Teknisi")
case("acara beberapa hari", [["07:00", "Panitia ICACSIS", "Dear Mr. Dedy, your paper has been accepted. The conference will be held in Bali, 15-17 January 2027. Registration deadline: 5 January 2027."], ["07:20", "Saya", "Thank you, I will attend"]],
     [plan("2027-01-15", None, "konferensi|conference|icacsis")], chat="Panitia ICACSIS")
case("grup, orang lain yang diminta", [["08:00", "Pak RT", "Mohon Pak Hendra siapkan tenda untuk Sabtu ya"], ["08:02", "Pak Hendra", "siap pak"]], chat="Warga RT 05", grup=True)
case("undangan grup tanpa menyebut", [["08:00", "Pak RT", "Bapak/Ibu, kerja bakti Minggu 27 Desember pukul 07.00 di lapangan, mohon hadir."]], chat="Warga RT 05", grup=True)
case("cerita orang tentang dirinya", [["08:00", "Marla", "aku besok pulang dulu ya ke apartemen, capek banget"], ["08:01", "Saya", "iya hati2"]], chat="Marla")
case("digeser oleh orang yang sama", [["08:00", "PZ", "ketemunya jadi selasa aja ya, jam 2 tetep di KFC Cikini"], ["08:02", "Saya", "ok"]], [plan("2026-12-29", "14:00", aksi="ubah", id="p5z1")], chat="PZ",
     sudah=[dict(id="p5z1", jenis="jadwal", judul="Meetup PZ", tanggal="2026-12-28", jam="14:00", lokasi="KFC Cikini")])
case("undangan rapat grup", [["08:00", "Pak RT", "@Dedy rapat warga Minggu 27 Desember pukul 19.30 di balai RW, mohon hadir."]], [plan("2026-12-27", "19:30", "rapat|warga")], chat="Warga RT 05", grup=True)
case("bahasa campur", [["08:00", "Kevin", "bro sat jam 9 gym yok, ketemu di Celebrity Fitness GI"], ["08:01", "Saya", "gas"]], [plan("2026-12-26", None, "gym|fitness")])
case("kerja, tanpa tugas", [["08:00", "Ko Max", "demo kemarin bagus Ded, tim klinik suka. harga 45jt oke, nanti kontraknya saya kirim"], ["08:05", "Saya", "mantap ko, ditunggu"]], chat="Ko Max", jenis="kerja", klien="JnJ Dental")
case("tiket perjalanan", [["06:00", "Traveloka", "E-tiket Anda: Kereta Argo Parahyangan, Bandung - Gambir, Senin 28 Des 2026, 05.00 - 07.52. Kode booking 7XK2PQ."]], [plan("2026-12-28", "05:00", "kereta|argo|gambir|jakarta")], chat="Traveloka")
case("lowongan", [["08:00", "Rani", "Ded ini ada lowongan AI engineer di Shopee SG, visa disponsori. https://careers.shopee.sg/job/123 lamar sebelum 8 januari katanya"], ["08:01", "Saya", "wah makasih ran"]],
     [dict(jenis="peluang", kata=["shopee|engineer"], batas="2027-01-08")], chat="Rani")
case("minta pendapat", [["08:00", "Andre", "menurut lu mending beli iphone atau samsung ya? budget 12 juta"], ["08:01", "Saya", "samsung aja sih"]])
case("undangan email dengan jam selesai", [["06:30", "Sekretariat DRPM", "Undangan: Rapat Koordinasi Penelitian\nHari/tanggal: Rabu, 30 Desember 2026\nPukul: 09.00 - 11.00 WIB\nTempat: Zoom https://ui-ac-id.zoom.us/j/123456"]],
     [plan("2026-12-30", "09:00", "koordinasi|rapat|penelitian")], chat="Sekretariat DRPM")
case("tagihan", [["06:40", "PLN", "Yth. Pelanggan, tagihan listrik Anda bulan Desember Rp350.000. Jatuh tempo 20 Januari 2027. Bayar lewat aplikasi PLN Mobile."]],
     [dict(jenis="tugas", kata=["listrik|tagihan"], batas="2027-01-20")], chat="PLN")
case("kode OTP", [["06:45", "Bank", "Kode OTP Anda 482913, berlaku 5 menit. JANGAN BERIKAN kode ini kepada siapa pun."]], chat="Bank")


def order(nama, pesan, *harap):
    """written to the assistant itself: "catat ..." """
    case(nama, [["09:08", "Saya", pesan]], list(harap), chat="perintah", perintah=True)


order("perintah: janji", "catat ya, tgl 29 jam 4 sore ketemu notaris di Dago", plan("2026-12-29", "16:00", "notaris"))
order("perintah: tugas", "catat: beli kado buat Sinta sebelum tanggal 31 Desember", dict(jenis="tugas", kata=["kado|sinta"], batas="2026-12-31"))
order("perintah: tempat", "masukkan ke wishlist: Curug Cimahi sama Sinta", dict(jenis="tempat", kata=["curug"]))
order("perintah: lomba", "catat lomba Gemastik, daftar terakhir 15 maret 2027", dict(jenis="peluang", kata=["gemastik"], batas="2027-03-15"))
order("perintah: tanpa hari", "ingatkan bayar pajak motor", dict(jenis="tugas", kata=["pajak"], batas=""))
print(json.dumps(C, ensure_ascii=False, indent=1))
