# Release Notes — Nothing Desktop OS

Catatan perubahan resmi setiap rilis **Nothing Desktop OS** (Windows 10 & 11 64-bit, native Rust + Direct3D 11 + Direct2D + DirectComposition).  
Setiap revisi menghasilkan file installer baru dengan nomor versi berbeda di folder `dist/`.

---

## v1.2.10 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.10.exe`

### Upgrade Full Debloat — Aman untuk Notifikasi + Matikan Iklan Windows & GameDVR
- **Notifikasi Windows & WA 100% Aman Saat Full Debloat (`src/optimizer.rs`):**
  - Menghapus `DisableBackgroundApps` (`GlobalUserDisabled = 1`) dari preset Debloat agar notifikasi background aplikasi Windows & WA tidak pernah terhambat.
- **Full Debloat Kini Lebih Lengkap & Tetap 100% Reversible:**
  - Menambahkan **`DisableWindowsAds`** (`ContentDeliveryManager` — matikan iklan Start Menu/Lockscreen, saran, dan auto-install app diam-diam) dan **`DisableGameDvr`** (`GameDVR_Enabled = 0`, `AppCaptureEnabled = 0` — meringankan beban GPU/FPS saat gaming).
  - Seluruh nilai asli otomatis disimpan di `optimizer-backup.json` dan dapat dipulihkan 1 klik lewat **`RESTORE DEFAULTS`**.

---

## v1.2.9 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.9.exe`

### Animasi Geser App Lebih Halus & Natural (`AppSlideHud` 144fps)
- **Animasi Masuk/Keluar Lebih Lembut (Tidak Mendadak):**
  - Menambahkan `app_slide.is_active()` ke loop animasi berkecepatan tinggi (`~144fps / 7ms`), memakai spring lembut (*critically damped* `175 / 26.5`) dengan kurva *smoothstep* opacity, scale-in halus (`0.93 → 1.0`), dan glide turun `20px`.
- **Geser Horizontal Lebih Terasa ala Mac:**
  - Jarak luncur ikon diperlebar (`±74px`) dengan clipping bersih di dalam kapsul + efek *distance-based fade & scale* dan sapuan cahaya directional tipis (`~240ms` cubic ease-out) searah perpindahan aplikasi.

---

## v1.2.8 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.8.exe`

### Geser Pindah App ala Mac (`Ctrl + Alt + ← / →`)
- **Pindah Aplikasi dengan Geser Horizontal (Tanpa `Alt+Tab`):**
  - **`Ctrl + Alt + ←`** — Geser pindah langsung ke **Aplikasi Sebelumnya**.
  - **`Ctrl + Alt + →`** — Geser pindah langsung ke **Aplikasi Berikutnya**.
  - Urutan aplikasi dikunci stabil seperti **macOS Spaces** (`[App 1] ↔ [App 2] ↔ [App 3]`), dilengkapi kapsul **App Slide HUD** animasi spring horizontal yang otomatis menghilang dalam `1.15s`.
- **Shortcut Tata Jendela Tetap Tersedia:**
  - **`Ctrl + Alt + Shift + ← / →`** — Tempel jendela ke **Setengah Kiri / Setengah Kanan**.
  - **`Ctrl + Alt + ↑`** (atau **`Ctrl + Alt + Enter`**) — **Maksimalkan (Penuh)**.
  - **`Ctrl + Alt + ↓`** — **Tengahkan / Restore**.

---

## v1.2.7 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.7.exe`

### Fallback Gaming `GetAsyncKeyState` (Tembus Blokir Hook Anti-Cheat)
- **Deteksi `Win`, `Alt+Tab`, & `Volume` via `GetAsyncKeyState` saat Game Fullscreen (`src/input.rs`, `src/main.rs`):**
  - Menambahkan `GameKeyFallback` read-only yang otomatis aktif **hanya** saat game fullscreen fokus dan `WH_KEYBOARD_LL` diblokir oleh anti-cheat kernel (seperti Riot Vanguard).
  - Otomatis deduplikasi (`200ms` window) terhadap `WH_KEYBOARD_LL` sehingga tidak pernah double-trigger di desktop maupun game non-Vanguard, serta 100% aman dari anti-cheat (tanpa hook tambahan / tanpa DLL injection).

---

## v1.2.6 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.6.exe`

### Perbaikan Overlay Gaming (`WS_EX_TOPMOST` Windowed Fullscreen)
- **Z-Order Re-Insertion (`HWND_NOTOPMOST → HWND_TOPMOST`):**
  - `OverlaySurface::ensure_topmost()` di `src/gpu.rs` kini melakukan re-insert atomik `HWND_NOTOPMOST → HWND_TOPMOST` tanpa mencuri fokus, sehingga **Volume Notch** dan **Notifikasi (WA / Antigravity)** dapat tampil di atas game *Windowed Fullscreen* yang memasang `WS_EX_TOPMOST` sendiri (seperti VALORANT `0x00040008`).
- **Respon Volume Notch Lebih Cepat (`120ms` WASAPI Poll + `200ms` Topmost Re-Assert):**
  - Polling perubahan volume Windows dipercepat dari `250ms` ke `120ms` agar indikator Volume Notch langsung muncul responsif saat volume diubah di dalam game bahkan ketika Riot Vanguard memfilter `WH_KEYBOARD_LL`.

---

## v1.2.5 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.5.exe`

### Perbaikan Gaming (VALORANT / Elevated Games) & Shortcut Geser App ala Mac
- **Volume Notch, `Alt+Tab`, & Tombol `Win` Kini Tembus Game Elevated (VALORANT / Riot Vanguard):**
  - Menghapus pengecualian `game_pass` untuk tombol `Win` di `src/input.rs`, sehingga menekan tombol `Win` di dalam game (mode *Windowed Fullscreen*) tetap membuka **DOTS.OS Start Menu** (kombinasi `Win+E/D/L/Shift+S/Arrow` tetap native).
  - Menambahkan `surface.ensure_topmost()` untuk Start Menu & Spotlight agar selalu tampil di atas jendela game borderless.
  - Installer kini mendaftarkan Scheduled Task `NothingDesktopOS_InstantLaunch` dengan privilege **`/RL HIGHEST`** (1x UAC saat install/update, selanjutnya otomatis tanpa pop-up saat nyalain PC) sehingga keyboard hook (`WH_KEYBOARD_LL`) tidak lagi diblokir Windows UIPI saat game Administrator fokus — 100% aman dari Vanguard (tanpa DLL injection).
- **Shortcut Geser & Tata Jendela App ala Mac (`Ctrl+Alt+Panah`):**
  - **`Ctrl + Alt + ←`** — Geser & tempel jendela aktif ke **Setengah Kiri** layar.
  - **`Ctrl + Alt + →`** — Geser & tempel jendela aktif ke **Setengah Kanan** layar.
  - **`Ctrl + Alt + ↑`** (atau **`Ctrl + Alt + Enter`**) — **Maksimalkan (Penuh)** jendela aktif.
  - **`Ctrl + Alt + ↓`** — **Tengahkan / Restore** jendela aktif (`74% × 80%`).
  - **`Ctrl + Alt + Shift + ← / →`** — Pindahkan jendela aktif ke **Monitor Sebelumnya / Berikutnya** (multi-monitor).
- **Windows Debloat — Full Debloat & Customize (`Settings → Windows Debloat`):**
  - Mode **`FULL DEBLOAT`** (1 klik) untuk menonaktifkan 8 grup app bawaan Windows (*Bing News/Weather, Xbox Game Bar/TCUI, Clipchamp/Solitaire, Cortana/Teams, Feedback/Tips, Maps/Mail, Quick Assist/Dev Home, Phone Link/Office Hub*) + 8 services & tweaks (*DiagTrack, SysMain, Windows Search, MapsBroker, RetailDemo/WER, Fax/RemoteRegistry, Widgets/Copilot, Telemetry/Bg Apps*).
  - Mode **`CUSTOMIZE`** (checklist interaktif 2 kolom) agar user bisa memilih sendiri app dan service mana saja yang ingin dinonaktifkan.
  - 100% aman & reversible: tidak pernah menyentuh Microsoft Store, Snipping Tool, Photos, Calculator, Terminal, Defender, maupun Riot Vanguard; status asli semua service otomatis di-backup di `%APPDATA%\NothingDesktopOS\debloat-services-backup.json` dan bisa dikembalikan lewat **`RESTORE DEFAULTS`**.
- **Perbaikan Stabilitas GPU:**
  - Mengamankan cache SVG di `src/gpu.rs` dengan `try_borrow()` / `try_borrow_mut()` agar tidak bisa panic `RefCell already borrowed`.

---

## v1.2.4 — 2 Januari 2027
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.4.exe`

### Fitur Baru & Perbaikan
- **Volume OSD Dipindah ke Notch Tengah Atas (20-Dot LED Matrix + Ikon Asli):**
  - Saat mengatur volume (keyboard / headset / Bluetooth), **Notch Tengah Atas (`y = 8px`)** langsung muncul dengan kapsul **20-titik LED dot-matrix** putih + kepala merah `#D71921`, ikon perangkat audio asli, dan angka **NDOT 47** (`%` / `MUTE`) — tetap tampil mulus saat Menu Bar auto-hide maupun saat game fullscreen.
- **Widget Suhu CPU & GPU (`CPU & GPU Temp` — Adaptive `1×1`, `2×1`, `2×2`):**
  - Menampilkan **suhu CPU (`°C`) dan suhu GPU (`°C`)** berdampingan dengan load `%`, thermal bar (otomatis merah `#D71921` saat `≥ 75°C`), dan info GPU/VRAM.
  - Membaca sensor GPU langsung via **`nvml.dll`** (0ms overhead, tanpa subprocess) dan suhu CPU via **Windows Thermal Zone** (tanpa perlu hak Admin).
- **Startup Instan Saat Baru Nyalain PC (Hilangkan Jeda Windows Default):**
  - Installer kini mendaftarkan **Windows Task Scheduler `ONLOGON`** (`NothingDesktopOS_InstantLaunch`, 0ms delay) + mengatur **`StartupDelayInMSec = 0`** agar Windows 11 tidak menunda startup selama ~10 detik.
  - `ShellGuard` kini dijalankan paling awal di `main()` (< 50ms) sebelum memuat 183 aset SVG, sehingga taskbar Windows langsung tergantikan begitu PC login.

---

## v1.2.3 — 30 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.3.exe`

### Perbaikan & Fitur Baru
- **Notifikasi Real-Time Universal (Semua Aplikasi Windows, Bukan Cuma Total Unread WA):**
  - `src/shell/wa_listener.rs` kini membaca langsung stream notifikasi real-time Windows (`wpndatabase.db-wal`) setiap `300ms` — menangkap **teks pesan asli & pengirim real-time** untuk WhatsApp Web, **Antigravity** (approval / agent finished), NVIDIA, Discord, Chrome/Brave/Edge, Steam, Telegram, Slack, dan notifikasi sistem lainnya.
  - Menambahkan ikon khusus notifikasi **`bell.svg`** (Phosphor Fill asli) untuk notifikasi umum + pemetaan ikon per aplikasi (`antigravity.svg`, `nvidia.svg`, `discord.svg`, `chrome.svg`, `steam.svg`, dll.) sehingga ikon yang muncul tidak lagi selalu WhatsApp.
- **Nothing Notes: Blok Teks, Select All (`Ctrl+A`), & Dialog `Save As` Windows Asli:**
  - Mendukung **drag-select (blok teks dengan mouse)** dengan highlight merah Nothing, **`Ctrl+A` (Select All)**, **`Ctrl+C`** (salin teks yang diblok), serta menimpa/menghapus teks terpilih saat mengetik, `Backspace`, `Delete`, atau `Ctrl+V`.
  - Tombol **`SAVE AS`** (dan `Ctrl+S`) kini membuka dialog **Windows Save As** asli (`.txt` / `.md` / `*.*`) untuk menyimpan catatan ke folder mana pun di PC (tetap disertai auto-save otomatis).
- **Bahasa Inggris sebagai Default (`English by Default`) & Terjemahan Menyeluruh (`ID | EN`):**
  - Bahasa default diubah ke **English (`Language::En`)** dan terjemahan `ID | EN` kini mencakup **Setelan (Profil & RAM, Optimizer, Slider)**, **Notes**, **Dock**, **Notch**, **Notifications**, **Start Menu**, **Spotlight**, **Calendar**, **Hidden Apps**, dan **Background Tray**.

---

## v1.2.2 — 29 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.2.exe`

### Fitur Baru Dock (Persis Bawaan Windows 11)
- **Preview Multi-Jendela di Dock (2–4 Tab/Jendela Sekaligus):**
  - Jika satu aplikasi membuka 2–3+ jendela (misal beberapa jendela Chrome, File Explorer, atau VS Code), hover ikon di Dock kini menampilkan **strip preview horizontal berdampingan** untuk semua jendela aktifnya (lengkap dengan live thumbnail & judul jendela), plus indikator 1–3 titik merah di bawah ikon.
- **Tutup Aplikasi Langsung dari Dock:**
  - Setiap kartu preview punya tombol **`×`** di pojok kanan atas untuk menutup jendela tersebut (`WM_CLOSE`), serta **Klik Kanan ikon Dock → `× Tutup Aplikasi` / `× Tutup Semua (N)`**.
- **Buka Jendela Baru untuk Aplikasi yang Sudah Terbuka:**
  - Bisa lewat 4 cara instan: klik tombol **`+ BARU`** di header preview Dock, **Klik Kanan ikon → `+ Jendela Baru`**, **Middle-Click (Klik Tengah)**, atau **Shift + Klik Kiri** pada ikon Dock.

---

## v1.2.1 — 29 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.1.exe`

### Perbaikan & Fitur Notifikasi
- **Perbaikan Total Bug Notifikasi Windows Hilang (`QUNS_BUSY` / Auto-DND):**
  - Ukuran layer overlay kini dikurangi `1px` tak kasat mata (`phys_h - 1`) sehingga Windows Shell tidak lagi salah mendeteksi DOTS.OS sebagai aplikasi fullscreen (`QUNS_BUSY`) yang memblokir semua notifikasi (WhatsApp Web, Antigravity, dll.).
- **Penangkap Notifikasi Universal Windows 11 (UI Automation) — Khusus DOTS.OS Tanpa Dobel:**
  - `src/shell/wa_listener.rs` kini menangkap semua notifikasi Windows 11 (WhatsApp Web di Chrome/Brave/Edge, Antigravity, Discord, dll.) lewat `IUIAutomation` pada `Windows.UI.Core.CoreWindow` (anti-cheat safe, tanpa DLL injection) dan langsung menyembunyikan banner bawaan Windows agar tidak muncul dobel.
- **Posisi Toast DOTS.OS Dikunci di Tengah Atas (Top-Center):**
  - Semua toast notifikasi masuk kini muncul rapi di **Tengah Atas** (tepat di bawah Notch di desktop, atau di tengah atas saat game fullscreen), lengkap dengan ring warna hijau untuk WhatsApp (`[Alt+R]`), merah `#D71921` untuk Antigravity, dan ikon SVG asli aplikasi.

---

## v1.2.0 — 29 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.2.0.exe`

### Fitur Baru
- **182 Ikon Aplikasi & Sistem Gaya *Solid Fill* Asli (+80 Ikon Baru):**
  - Menambahkan **20 ikon bawaan Windows & Microsoft 365** (`Edge`, `Word`, `Excel`, `PowerPoint`, `OneNote`, `Teams`, `Outlook`, `OneDrive`, `Paint`, `Command Prompt`, `Registry`, `Clipboard`, `Camera`, `Clock`, `Voice Recorder`, `Mail`, `Task View`, `Windows Backup`, `Snipping`, `Sticky Notes`) + **60 ikon software populer** (`Spotify`, `Telegram`, `Zoom`, `Slack`, `VS Code`, `Cursor`, `OBS Studio`, `DaVinci Resolve`, `CapCut`, `Figma`, `Notion`, `Obsidian`, `Roblox`, `Minecraft`, `Epic Games`, `Battle.net`, `EA`, `Ubisoft`, `GOG`, `VLC`, `7-Zip`, `qBittorrent`, `Git`, `Docker`, `Postman`, `JetBrains`, `Android Studio`, `Unity`, `Unreal Engine`, `Canva`, `Audacity`, `FL Studio`, `Ableton`, dll.) — 100% solid-fill asli.
- **Per-App Active Volume Mixer (WASAPI) + Dropdown Multi-Output Tanpa Batas (Notch → Tab `AUDIO`):**
  - Pil output aktif kini bisa diklik untuk membuka **dropdown scrollable** yang mendukung **1 sampai 10+ perangkat output** (Headset, Speaker, HDMI/Monitor, Bluetooth, DAC/Interface) tanpa terpotong.
  - Menambahkan **Per-App Active Volume Mixer** berbasis Windows WASAPI (`ISimpleAudioVolume`): setiap aplikasi yang sedang aktif memutar suara (Chrome, Spotify, Discord, Valorant, dll.) punya **slider volume sendiri**, **1-klik mute pada ikon aplikasi** (berubah merah `#D71921`), titik indikator hijau saat aktif, scroll roda mouse `±5%`, serta tombol **`RESET 100%`**.
- **Pengatur Skala Ukuran Seluruh UI (1 Slider Global `75% – 150%`):**
  - Menambahkan 1 slider **`04 · SKALA UKURAN UI`** di **Setelan (Customize Studio)** lengkap dengan tombol cepat **`100%` (1080p)**, **`125%` (2K / 1440p)**, dan **`150%` (4K)**.
  - Mengubah ukuran seluruh antarmuka DOTS.OS (Menu Bar, Dock, Notch, Spotlight, Setelan, Widget, Alt+Tab, Toast) secara tajam & proporsional lewat transformasi Direct2D, langsung tersimpan otomatis di `config.json`.

---

## v1.1.7 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.7.exe`

### Fitur Baru & Perbaikan
- **102 Ikon Aplikasi & Sistem Gaya *Solid Fill* Asli:**
  - Mengganti ikon outline di `assets/icons/` dengan **ikon solid fill asli** dari **Simple Icons** + **Phosphor Fill** (termasuk **FigCraft** versi bunglon/gecko, **ChatGPT/OpenAI**, **LinkedIn**, **Xbox**, **Adobe Creative Cloud**, **Monitor**, dan **Columns 3**).
  - Menambahkan pembersih bounding-rect transparan `256×256` di `tint_svg_markup` agar Direct2D mewarnai semua ikon Phosphor Fill dengan tajam.
- **Alt+Tab DOTS.OS Aktif Saat Main Game:**
  - Memperbaiki bug di `classify_alt_tab_key` (`src/input.rs`) yang sebelumnya meneruskan `Alt+Tab` ke switcher bawaan Windows saat `game_passthrough` aktif. Sekarang **`Alt+Tab` membuka switcher DOTS.OS** di atas game borderless/windowed-fullscreen.

---

## v1.1.6 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.6.exe`

### Perbaikan
- **Mencegah File Explorer Hang Saat Drag & Drop ke Browser:**
  - Ketika tombol kiri mouse ditahan dari aplikasi eksternal (`lbutton_down && !self_dragging`, seperti saat menyeret file dari File Explorer ke Chrome/Brave/Edge), kedua layer overlay (`surface` dan `widget_surface`) otomatis dipertahankan **`WS_EX_TRANSPARENT` (tembus klik penuh)** sampai tombol dilepas.
  - Mencegah benturan `SetWindowPos(SWP_FRAMECHANGED)` dan `IDropTarget` dengan proses OLE `DoDragDrop` Windows Explorer.

---

## v1.1.5 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.5.exe`

### Perbaikan
- **Jalur Peluncuran Resmi Snipping Tool (`ms-screensketch:`):**
  - Mengubah peluncuran Snipping Tool di **Spotlight**, **Start Menu**, **Notch (Tab Tangkap Layar)**, dan **Widget Quick Actions** dari alias `SnippingTool.exe` ke protokol UWP resmi Windows 11 **`ms-screensketch:`** (dengan fallback ke `SnippingTool.exe`), untuk menghindari hang saat transisi capture → editor.

---

## v1.1.4 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.4.exe`

### Fitur Baru
- **Dukungan Bahasa Indonesia / English (`ID | EN`):**
  - Menambahkan tombol saklar bahasa **`ID | EN`** di bar header **Setelan (Customize Studio)** (sebelah kiri tombol `×`, selalu bisa diakses dari tab mana pun).
  - Pilihan bahasa disimpan otomatis di `config.json` (`language: "Id" | "En"`) dan langsung diterapkan ke **Setelan**, **Notch (Musik/Audio/Timer/Tangkap)**, dan **Widget Picker (25 widget + 5 kategori)** tanpa restart.
- **Aset Logo Resmi `DOTS.OS` (Horizontal & Stacked):**
  - Menambahkan varian putih + asli (hitam) ke `assets/logo/` dengan titik merah asli (`#D51820` / `RGB(213, 24, 32)`) dipertahankan 100% utuh, dan ikut dikemas ke dalam installer.

---

## v1.1.3 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.3.exe`

### Perbaikan
- **Snipping Tool Membuka Jendela Editor Bawaan Windows Penuh:**
  - Mengubah target peluncuran Snipping Tool di **Spotlight**, **Start Menu**, **Notch (Tab Tangkap Layar)**, dan **Widget Quick Actions** dari `ms-screenclip:` / `Win+Shift+S` (yang hanya membuka bar potong cepat tanpa editor) menjadi **`SnippingTool.exe`** (dengan fallback otomatis `ms-screensketch:`).
  - Hasil tangkapan layar kini langsung terbuka di jendela aplikasi Snipping Tool bawaan Windows sehingga bisa langsung dicoret-coret / anotasi / crop.

---

## v1.1.2 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.2.exe`

### Fitur Baru
- **Notifikasi Update Otomatis dari GitHub Releases (`akbarfitron/dot-os`):**
  - Saat aplikasi dijalankan, `dot-os` otomatis mengecek rilis terbaru di GitHub di belakang layar (6 detik setelah startup, 0 RAM saat idle, tanpa jendela CMD).
  - Jika ada versi lebih baru, muncul notifikasi toast dan tombol merah **`UPDATE vX.Y.Z`** di **Setelan → Profil & RAM** untuk langsung mengunduh & membuka installer terbaru.
  - Tersedia juga tombol manual **`CEK UPDATE`** di **Setelan → Profil & RAM**.

---

## v1.1.1 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.1.exe`

### Perbaikan Utama
- **Layer Desktop Native untuk Widget (`OverlaySurface::new_desktop_layer`):**
  - Widget desktop kini dirender pada surface DirectComposition terpisah yang menempel langsung di Z-order desktop Windows (di atas wallpaper & ikon desktop, di bawah semua jendela aplikasi).
  - Memperbaiki glitch visual saat jendela aktif (File Explorer, Chrome, dll.) digeser menimpa widget: **tidak ada lagi potongan patah/delay 250ms, tidak ada celah 7px shadow border, dan tidak lagi menembus title bar**. Windows DWM secara native merender sudut melengkung & bayangan jendela aktif tepat di atas widget di 60–240Hz.
  - Tetap mendukung **`Win+D`** (Show Desktop), interaksi klik/scroll pada area widget yang tidak tertutup, serta otomatis naik ke lapisan atas saat masuk **Mode Edit / Drag / Widget Picker**.

---

## v1.1.0 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.1.0.exe`

### Fitur Baru
- **20 Opsi Widget Desktop Baru (Total 25 Widget Interaktif):**
  - *Sistem & Performa PC:* **CPU Load Dial** (live Win32 `GetSystemTimes` + grafik 16-core LED), **GPU Temp & Load** (DXGI adapter & VRAM), **Storage Drives** (auto-detect drive C/D/E/F bebas/total), **Network Speed** (live down/up MB/s + histogram), **Battery & Power** (Binary Flip putih + status AC/charging).
  - *Waktu, Fokus & Kalender:* **Analog Clock**, **World Clock** (Jakarta, Tokyo, London, New York), **Pomodoro Focus** (1-klik Mulai/Jeda + preset 25m/50m/5m), **Stopwatch** (Start/Jeda/Lap/Reset), **Mini Calendar** (tanggal harian, minggu berjalan, hingga grid bulan penuh).
  - *Produktivitas & Catatan Cepat:* **Checklist To-Do** (Binary Flip 1-klik centang & tersimpan otomatis), **Countdown Event** (`H-14` dengan tombol `-1/+1`), **Clipboard Vault** (riwayat 3 teks terakhir + 1-klik salin ulang), **Mini Calculator** (keypad interaktif langsung di desktop), **Daily Quote** (kutipan editorial *Newsreader*, 1-klik ganti).
  - *Kontrol, Media & Gaya Hidup:* **Volume Dial** (scroll roda mouse / klik untuk atur volume master Windows), **Quick Launch 4** (4 pintasan app 1-klik), **Gaming Ping** (cek latency & packet loss real-time), **Photo Frame** (galeri interaktif), **Quick Actions** (Lock PC, Screenshot, Layar Mati, Mute 1-klik).
- **Semua 25 Widget Resizable Adaptif:**
  - Mendukung 1-klik tombol **`[⤢]`** (`1×1` → `2×1` → `2×2`) maupun tarik bebas sudut kanan-bawah (**`136px – 440px`**), otomatis menyesuaikan isi layout tanpa teks terpotong, snap grid `16px`, dan tersimpan otomatis di `widgets.json`.
- **Widget Picker 25 Opsi dengan Filter Kategori & Scroll:**
  - Tab filter **`SEMUA` · `SISTEM` · `WAKTU` · `KERJA` · `KONTROL`** + scroll roda mouse + scrollbar merah.
- **Jendela Settings & Aplikasi Bawaan Bisa Digeser:**
  - **Customize Studio (Settings)**, **Nothing Calculator (N-Calc)**, dan **Nothing Notes** sekarang bisa di-drag lewat title bar atas layaknya jendela Windows biasa (dilengkapi indikator grip tipis di tengah atas dan batas aman layar).

### Perbaikan
- **Widget Tidak Lagi Hilang Saat Tertimpa Sebagian:**
  - Menggunakan **Direct2D geometric masking** (`ID2D1GeometryGroup` + `PushLayer`) sehingga hanya bagian widget yang benar-benar tertutup jendela aktif yang terpotong — area widget yang tidak tertutup tetap tampil jelas dan bisa diklik, sedangkan area tertutup tetap tembus klik ke jendela aktif.
- **Spotlight Lebih Bersih:**
  - Path lokasi file mentah di sebelah kanan baris hasil pencarian Spotlight dihapus agar tampilan fokus pada ikon + nama aplikasi.

---

## v1.0.0 — 28 Desember 2026
**Installer:** `dist\NothingDesktopOS-Setup-v1.0.0.exe`

### Rilis Perdana Installer Mandiri
- **Core Shell Ringan (<25 MB RAM idle):** Menu Bar 3-pil, Dynamic Notch (Musik GSMTC + equalizer animasi, Audio Output Switcher, Timer, Tangkap Layar, 3 tombol Power compact), Dark Glass Dock (toggle minimize & raise Z-order, hover preview jendela), Start Menu, Alt+Tab dengan preview jendela asli, Spotlight (`Alt+Space` & langsung ketik dari tombol `Win`), Volume OSD, Lockscreen, Hidden Apps & Background Tray Popover, Notifikasi Gaming WhatsApp + balas cepat `Alt+R`.
- **102 Ikon SVG Asli** untuk semua aplikasi PC & bawaan Windows + variasi gaya fill/monokrom.
- **4 Font Nothing OS Bundled Offline:** `NDOT 47`, `Geist`, `Geist Mono`, dan `Newsreader` terpasang otomatis per-user tanpa butuh hak admin.
- **Multi-Resolusi & Auto-Start:** Adaptasi otomatis saat resolusi/rasio layar berubah dan aktif otomatis saat menyalakan Windows.
