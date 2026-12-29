# User guide / Panduan pengguna

> English first, Bahasa Indonesia below.

## First start

The welcome wizard asks for language and theme, shows a read-only system check (what this Windows
installation allows WinCore to do), explains Core Protection and backups, and lets you keep the
**Balanced** profile. Nothing on your system is changed by the wizard; it stores a reference snapshot of
your current services, startup items and tasks so you can compare and restore later.

## Standard user vs. administrator

WinCore runs as a standard user. When an action needs administrator rights (for example changing a
service or an HKLM startup item) Windows shows one UAC prompt for that action. You can also choose
**Restart as administrator** in the top bar.

## Pages

* **Dashboard** – live CPU, memory, disk, network, GPU, battery, uptime, top processes and
  recommendations. Values Windows does not expose on your machine show **N/A** with an explanation
  (hover).
* **Processes** – right-click a row for: Properties, End process, End process tree, Restart,
  Suspend/Resume, Set priority, Set CPU affinity, Open file location, Verify signature, Add to whitelist,
  Create automation rule. Double-click opens Properties; ↑/↓ move the selection; Enter opens it.
  *Ending a process* first asks the app to close normally. If it does not close in time you are asked
  separately whether to force it. Protected processes cannot be changed.
* **Background Apps** – apps without a visible window, grouped. Tick apps and press *Close selected*.
* **Windows Services** – right-click a service. Every change shows a review dialog: status, dependent
  services, risk and impact; the configuration is backed up and the result is verified.
* **Startup Manager** – toggle entries on/off. Disabling uses the same mechanism as Task Manager; nothing
  is deleted. *Restore original* returns an entry to the backed-up state.
* **Scheduled Tasks** – enable/disable or run tasks. Windows security and maintenance tasks are protected.
  "Hide Microsoft tasks" is on by default.
* **Smart Optimizer** – *Scan system* builds a plan of optional, non-protected items. Untick anything you
  want to keep and press *Apply selected*. WinCore creates a backup snapshot, applies the changes (one UAC
  prompt if needed) and shows **measured** CPU and memory before/after. Estimates are labelled as estimates.
* **Storage Optimizer** – *Analyze. Clean. Optimize. Recover.* Twelve tabs: Overview, Storage Analyzer
  (treemap of what uses the space), Smart Cleaner (temporary files and caches by category), Large Files,
  Duplicate Files, Empty Folders, Old Files, Disk Health, Drive Optimizer (Windows Optimize Drives and chkdsk),
  Quarantine, Cleaning History and Settings. Scanning never changes anything. Every removal is confirmed,
  re-checked against the scan and logged; quarantined files can be restored. External and network drives are
  only scanned after you agree. Details: [STORAGE_OPTIMIZER.md](STORAGE_OPTIMIZER.md).
* **Performance Monitor** – charts for 1 min, 5 min, 15 min, 1 h and 24 h; history older than one hour
  comes from per-minute averages stored locally.
* **Optimization Profiles** – Balanced, Performance, Gaming, Developer, Battery Saver and custom profiles.
  Activating a profile can switch the Windows power plan and lower the priority of background apps; it is
  undone with *Restore previous profile*. When you register game executables in the Gaming profile, it reverts automatically after the game exits.
  The **Whitelist** at the bottom lists apps that the optimizer and automation never touch.
* **Automation Rules** – rules such as "if Teams uses more than 40 % CPU for 60 s, lower its priority".
  Automation is off until you enable it in Settings → Automation, and every new rule starts disabled.
* **System Information** – export as TXT, JSON or CSV.
* **Activity Logs** – every action (successful, failed or blocked) with filters and CSV/JSON export.
* **Backup & Restore** – snapshots and individual backup items. If something was changed again after
  WinCore's backup you get a *conflict* warning and decide whether to overwrite. You can also create a
  Windows System Restore Point.
* **Settings** – language, theme, compact mode, tray behaviour, run at sign-in, refresh intervals,
  retention, thresholds, automation, backups, settings export/import, knowledge base import.

## Tray

Closing the window hides WinCore to the tray (configurable). The tray menu offers Open, Quick Scan, Smart
Optimize, profiles, Pause/Resume Automation and Exit. While hidden, WinCore polls less often.

## Uninstalling

The uninstaller (Setup version) checks whether WinCore made changes that were not restored and offers to
restore them. Tick *Delete the application data* to remove settings, logs and backups
(`%LOCALAPPDATA%\WinCoreManager`). The MSI uninstaller does not offer these two steps; restore changes in
Backup & Restore before uninstalling the MSI version.

---

## Mulai pertama kali

Wizard selamat datang menanyakan bahasa dan tema, menampilkan pemeriksaan sistem (hanya baca),
menjelaskan Core Protection dan pencadangan, serta menyarankan profil **Balanced**. Wizard tidak mengubah
sistem; ia hanya menyimpan snapshot referensi layanan, item startup, dan tugas saat ini.

## Ringkasan halaman

* **Dasbor** – CPU, memori, disk, jaringan, GPU, baterai secara langsung. Nilai yang tidak tersedia
  ditampilkan **T/A** beserta penjelasan.
* **Proses** – klik kanan untuk mengakhiri, memulai ulang, menangguhkan, mengatur prioritas/afinitas,
  membuka lokasi file, memverifikasi tanda tangan, menambah daftar putih, atau membuat aturan otomatisasi.
  Proses yang dilindungi tidak dapat diubah. Aplikasi selalu diminta menutup secara normal terlebih dahulu.
* **Aplikasi Latar Belakang** – pilih aplikasi lalu *Tutup yang dipilih*.
* **Layanan Windows** – setiap perubahan ditinjau (dependensi, risiko, dampak), dicadangkan, lalu
  diverifikasi.
* **Manajer Startup** – aktif/nonaktifkan item; tidak ada yang dihapus.
* **Tugas Terjadwal** – aktifkan/nonaktifkan atau jalankan; tugas keamanan Windows dilindungi.
* **Smart Optimizer** – *Pindai sistem*, tinjau rencana, *Terapkan yang dipilih*; hasil sebelum/sesudah
  diukur secara nyata.
* **Storage Optimizer** – *Analisis. Bersihkan. Optimalkan. Pulihkan.* Analisis penyimpanan (treemap),
  Pembersih Pintar per kategori, file besar/duplikat/lama, folder kosong, kesehatan disk, optimasi drive
  (Optimize Drives Windows dan chkdsk), karantina, riwayat, dan pengaturan. Pemindaian tidak mengubah apa pun;
  setiap penghapusan dikonfirmasi, diperiksa ulang, dan dicatat. Drive eksternal/jaringan hanya dipindai
  dengan izin Anda.
* **Profil Optimasi**, **Aturan Otomatisasi** (nonaktif secara bawaan), **Informasi Sistem**,
  **Log Aktivitas**, **Cadangan & Pemulihan**, **Pengaturan**.

Saat uninstall (versi Setup), Anda ditawari memulihkan perubahan yang dibuat WinCore, dan dapat memilih
menghapus data aplikasi.
