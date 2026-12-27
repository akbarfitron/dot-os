# Nothing Desktop OS — Spesifikasi Desain & Arsitektur

**Tanggal:** 2026-12-27  
**Workspace Proyek Baru:** `F:\NOTHING-OS` *(terpisah total dari proyek lain)*  
**Master Desain Visual:** `C:\Users\akbar\Documents\ArtCraft\Agents\FigCraft\nothing-desktop-os-master.figcraft` (9 Halaman)  
**Aset Ikon SVG Asli:** `C:\Users\akbar\Documents\ArtCraft\Agents\FigCraft\nothing-icons\` (18 SVG *Nothing-LawnIcons*)

---

## 1. Tujuan Utama & Alasan (The Why)

Windows bawaan terasa terlalu berat, boros RAM (idle 4–5 GB akibat *Windows Widgets/WebView2, Copilot, Telemetry, indexing*, dan overhead `explorer.exe`), serta tampilannya monoton.

**Nothing Desktop OS** dibangun untuk pemakaian harian pribadi di PC Windows 10/11 (64-bit) dengan dua misi yang berjalan bersamaan:
1. **Ringan & Hemat RAM ala Atlas OS (100% Reversible):** Mematikan bloatware/service pemakan RAM bawaan Windows secara aman (bisa di-restore 1 klik tanpa install ulang), plus opsi mengganti shell `explorer.exe` dengan shell native Rust (~15–25 MB RAM).
2. **Identitas Visual Nothing OS 5.0 × Dark Transparent Glass:** Mengganti seluruh pengalaman antarmuka—Beranda, Layar Kunci, Dock Glass Gelap, Split Menu Bar, Control Center, Notifikasi + Overlay WhatsApp saat main game, Spotlight, Widget `1×1/2×1/2×2`, dan 11 aplikasi bawaan Windows—dengan animasi **smooth, seamless, 60–144Hz**, tanpa mengorbankan FPS atau keamanan anti-cheat.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Jejak RAM & CPU ekstrem rendah:** Shell inti `< 25 MB RAM` saat idle, `< 0.2% CPU` idle, tanpa Electron / Chromium / WebView2.
- **Animasi 60–144Hz interruptible:** Fisika *spring* yang mengikuti kecepatan kursor dan bisa dibalik di tengah jalan, plus *Interactive Dot-Matrix Engine* (dot-ripple unlock, bar LED musik, titik cuaca).
- **Mode Game Anti-Cheat Safe:** Nol DLL injection, nol patch kernel (aman untuk Vanguard, EAC, BattlEye). Otomatis menjeda animasi latar saat game fullscreen aktif.
- **Notifikasi WhatsApp Kiri Atas Saat Main Game (Ala Discord):** Muncul tipis & *click-through* di pojok kiri atas tanpa mencuri fokus aim/mouse; tekan hotkey **`Alt+R`** untuk mengetik balasan inline dan tekan **`Enter`** agar pesan terkirim & kendali langsung kembali ke game tanpa Alt-Tab.
- **Reversible Atlas-Style Optimizer:** Semua tweak Windows (matikan Widgets/Copilot/Telemetry/Startup bloat, serta *Shell Replacement Mode*) dicatat dengan *snapshot* sebelum diubah dan memiliki tombol **Restore Default Windows** + hotkey darurat **`Ctrl+Alt+Shift+R`** untuk menghidupkan kembali `explorer.exe`.
- **11 Aplikasi Pengganti Seragam:** File Explorer, Kalkulator N-Calc, Kalender, Catatan/Notepad, Jam/Timer, Cuaca, Galeri Foto, Perekam Suara, Pemutar Musik, Monitor Sistem, dan Pengaturan.

### Non-Goals
- Bukan distribusi Linux atau OS kernel baru dari nol (semua game & software Windows tetap berjalan native).
- Bukan distro publik/komersial pada tahap awal—fokus 100% untuk setup pribadi pengguna.
- Tidak memodifikasi file sistem biner Windows secara destruktif atau menghapus Windows Defender/Update secara permanen.

### Anti-Goals (Kegagalan Meskipun Secara Teknis Jalan)
- Menambah beban RAM/CPU di atas Windows atau menyebabkan *stutter/input lag* saat bermain game.
- Pop-up notifikasi yang mencuri fokus jendela atau menghalangi area tengah/aim saat main game.
- Ikon placeholder/buatan kasar—seluruh ikon wajib memakai vektor SVG asli dari *Nothing-LawnIcons* dalam kontainer lingkaran seragam.
- Membutuhkan install ulang Windows untuk kembali ke kondisi standar.

---

## 3. Pendekatan Teknis yang Dipertimbangkan & Dipilih

| Pendekatan | Ringkasan | Trade-Off | Keputusan |
| :--- | :--- | :--- | :--- |
| **A · Native Rust Shell + Reversible Atlas-Style Optimizer** | Shell & 11 app native Rust (Direct2D/D3D11/DirectComposition) ~20 MB RAM + modul debloat/optimizer Windows 100% reversible + opsi ganti `explorer.exe`. | Hemat ~1–2 GB RAM Windows + aman anti-cheat + tanpa install ulang. Lockscreen bawaan `Win+L` tetap dijaga Windows, jadi Lockscreen Nothing berjalan sebagai mode kunci overlay instan (`Ctrl+Alt+L` / idle). | **DIPILIH** |
| **B · Custom Windows ISO / Playbook Permanen (AME Wizard)** | Hapus permanen Defender/Update/Store/Edge lewat playbook + bundle shell. | RAM idle paling rendah (~1.2–1.6 GB), tapi butuh install ulang Windows, rawan rusak update/driver, dan tidak reversible. | Ditolak |
| **C · Linux Minimalis (Wayland/Hyprland)** | Pindah penuh dari Windows ke Linux ~500 MB RAM. | Ringan absolut, tapi game anti-cheat Windows & app desain Windows tidak bisa jalan native. | Ditolak |

---

## 4. Sistem Desain Visual & Aset (Terkunci di FigCraft)

- **Tipografi 4-Lapis (Sudah Terinstall di Windows):**
  - `NDOT 47 (inspired by NOTHING)` — brand mark `NOTHING (R)`, jam, suhu, timer, angka hero.
  - `Newsreader` — Editorial Serif untuk judul layar besar (*Pengaturan, Foto & Album, Jakarta*) dan jam Layar Kunci klasik.
  - `Geist` — UI sistem, menu, catatan, daftar berkas.
  - `Geist Mono` — telemetri EXIF, badge Micrographics, tombol kalkulator, indikator status.
- **Warna:** True Black `#000000`, Surface `#0E0E11`–`#1A1A1E`, Border `1px` `#FFFFFF20`, **Binary Flip** aktif `#1A1A1E ↔ #FFFFFF` (teks hitam), aksen bedah **Nothing Red `#D71921`**, WhatsApp Gaming HUD `#25D366`, dan **Dock Dark Transparent Glass `#09090DC2`**.
- **Bentuk Primitif:** Hanya 3 primitif yang dicampur bebas — **Lingkaran `1×1`**, **Stadium Pill `2×1`**, dan **Rounded Square `2×2`** (tanpa kotak seragam monoton).
- **Paket Ikon:** 100% vektor SVG asli dari `Nothing-LawnIcons` dengan 4 variasi (*Dark Monokrom, Light Invert, Dark Glass Dock, Live Merah Nothing*).

---

## 5. Arsitektur & Pembagian Tahap Build (4 Milestone)

Karena ruang lingkup proyek mencakup Shell OS + Optimizer + 11 Aplikasi, pembangunan dibagi menjadi **4 Milestone independen** agar bisa langsung dipakai harian sejak Milestone 1:

### Milestone 1 · Core Shell, Gaming WhatsApp HUD & Atlas-Style Optimizer
1. **Engine Render & Motion (Rust + D3D11 + Direct2D + DirectComposition):**
   - Pipeline animasi *interruptible spring* (60–144Hz mengikuti refresh rate monitor) + *Dot-Matrix shader/renderer*.
   - Deteksi game fullscreen otomatis (*foreground window + DXGI/DWM check*) → jeda animasi latar.
   - Hook keyboard global (`WH_KEYBOARD_LL`) di thread terpisah `THREAD_PRIORITY_TIME_CRITICAL` agar 0ms input lag saat main game.
2. **Split 3-Pill Menu Bar + Dark Transparent Glass Dock:**
   - Bar atas 3 kapsul (Menu/Brand kiri, Live Media/REC tengah, Status/Notif/Control Center kanan).
   - Dock glass transparan gelap di bawah dengan 18 ikon SVG Nothing asli, kurva *spring magnification* 1.45×, live window preview, klik kanan (Pin/Baru/Tutup), drag reorder, dan auto-hide 3px saat fullscreen.
3. **Control Center Bento Asimetris & Split Notifikasi + Gaming WhatsApp Overlay:**
   - Control Center: 2 pill `2×1` + kotak Bluetooth `2×2` + 4 lingkaran `1×1` binary flip + slider putih tebal (Brightness, Volume, Opacity Glass Dock).
   - Notifikasi tenang di sisi kiri + **Mode Game Overlay Kiri Atas (ala Discord):** mendengarkan notifikasi WhatsApp Desktop lewat Windows *UserNotificationListener* + balas langsung lewat *UIA/Toast Inline Reply Action* saat tekan **`Alt+R`** → ketik → **`Enter`** (mengembalikan fokus ke game secara instan tanpa Alt-Tab dan aman bagi akun WhatsApp resmi).
4. **Spotlight (`Alt+Space`), App Library (`Win`) & Lockscreen (`Ctrl+Alt+L`):**
   - Spotlight dengan kalkulator instan (`NDOT 47`), pencarian app/berkas `<20ms`, dan aksi cepat sistem.
   - Lockscreen Nothing (*Micrographics*, *Editorial Serif*, *Dot-Matrix*, slot widget, dot-ripple unlock).
5. **Atlas-Style Lite Optimizer (100% Reversible):**
   - Toggle aman untuk mematikan *Windows Widgets/WebView2*, *Copilot*, *Telemetry services*, *Startup bloat*, serta *Shell Replacement Mode* (mengganti `explorer.exe`) dengan backup konfigurasi otomatis & tombol darurat **`Ctrl+Alt+Shift+R`**.

### Milestone 2 · Sistem Widget Interaktif (`1×1 · 2×1 · 2×2`)
- Engine grid desktop dengan *Edit Mode* (drag & snap, ubah ukuran `1×1 ↔ 2×1 ↔ 2×2`, atur opacity/blur).
- 16 widget asli Nothing: Jam Analog (jarum vektor presisi), RealFeel `24°`, Away Time, Kompas Angin, Perekam Tape-Reel, Quick Lock, Ring Baterai, RAM Radial Pill, Agenda Micrographics, Earbuds L/R, Voice Capture Pill, Media LED Equalizer, Mini N-Calc, CPU Dot-Matrix, Catatan Putih Invert, dan Glyph Countdown 12-Tick.

### Milestone 3 · 4 Aplikasi Produktivitas Inti (Apps 01–04)
- Semua jendela borderless Nothing (`— □ ×` minimal, kanvas `#08080A`, tanpa chrome Windows):
  1. **File Explorer** (pie storage merah, kartu Bento Media/Dokumen, daftar folder pill, operasi copy/move/delete/search native Win32).
  2. **Kalkulator N-Calc** (mode standar & scientific, tombol bulat + kolom operator merah).
  3. **Kalender** (grid bulan + timeline harian garis merah + penyimpanan jadwal lokal/ICS).
  4. **Catatan & Notepad** (masonry putih/merah + editor teks/Markdown super cepat).

### Milestone 4 · 7 Aplikasi Utilitas, Media & Sistem (Apps 05–11)
  5. **Jam, Alarm & Timer 12-Tick** (peta dunia dot-matrix + alarm + stopwatch/timer).
  6. **Cuaca** (kanvas dot-grid, Open-Meteo API gratis tanpa kunci, kartu telemetri dotted wireframe).
  7. **Galeri Foto** (viewer cepat, grid penuh, pembaca EXIF monospace).
  8. **Perekam Suara** (WASAPI capture ringan, tombol tape-reel 4-kuadran, simpan WAV/M4A).
  9. **Pemutar Musik** (kontrol media lokal + SMTC sinkron Spotify/sistem, scrubber LED dot-matrix).
  10. **Monitor Sistem** (pengganti Task Manager: grid dot-matrix CPU, gauge RAM/GPU, daftar proses & kill).
  11. **Pengaturan** (pemilih font `Newsreader / Geist`, pengaturan Dock/Glass, Optimizer Atlas-Style, pemilih variasi 4 gaya ikon).

---

## 6. Keputusan Teknis yang Diambil Builder (Untuk Dicek User)
1. **Balas WhatsApp saat main game memakai Windows Notification Reply API resmi** (bekerja otomatis dengan aplikasi **WhatsApp Desktop** resmi dari Microsoft Store) sehingga tidak butuh login ulang/bot tidak resmi dan 100% aman dari blokir akun.
2. **Rust + Win32/Direct2D/Direct3D11 (bukan Tauri/Electron)** dipilih agar target RAM `< 25 MB` benar-benar tercapai (Tauri/WebView2 saja sudah memakan ~80–150 MB RAM per jendela).
3. **Konfigurasi disimpan atomik di `%APPDATA%\NothingDesktopOS\config.json`** dan backup tweak Windows disimpan di `%APPDATA%\NothingDesktopOS\optimizer-backup.json` sebelum perubahan registry/service apa pun dijalankan.
