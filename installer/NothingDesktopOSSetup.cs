using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Win32;

namespace NothingDesktopOSSetup
{
    static class Program
    {
        public const string AppName = "Nothing Desktop OS";
        public const string AppExe = "nothing-os.exe";
        public const string AppVersion = "1.0.0";
        public const string UninstallKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\NothingDesktopOS";
        public const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";

        [STAThread]
        static void Main(string[] args)
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);

            bool silent = false;
            bool uninstall = false;
            string customDir = null;

            foreach (string raw in args)
            {
                string a = raw.Trim();
                if (a.Equals("--silent", StringComparison.OrdinalIgnoreCase) ||
                    a.Equals("/S", StringComparison.OrdinalIgnoreCase))
                    silent = true;
                else if (a.Equals("--uninstall", StringComparison.OrdinalIgnoreCase))
                    uninstall = true;
                else if (a.StartsWith("--dir=", StringComparison.OrdinalIgnoreCase))
                    customDir = a.Substring(6).Trim('"');
            }

            string defaultDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Programs",
                "NothingDesktopOS");
            string installDir = string.IsNullOrWhiteSpace(customDir) ? defaultDir : customDir;

            if (uninstall)
            {
                InstallerEngine.RunUninstall(installDir, !silent);
                return;
            }

            if (silent)
            {
                try
                {
                    InstallerEngine.RunInstall(installDir, true, false, false, null);
                }
                catch (Exception ex)
                {
                    try
                    {
                        string logDir = Path.Combine(
                            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                            "NothingDesktopOS");
                        Directory.CreateDirectory(logDir);
                        File.AppendAllText(Path.Combine(logDir, "setup-error.log"),
                            DateTime.Now.ToString("s") + " " + ex + Environment.NewLine);
                    }
                    catch { }
                    Environment.ExitCode = 1;
                }
                return;
            }

            Application.Run(new SetupForm(installDir));
        }
    }

    static class InstallerEngine
    {
        public static bool IsProcessRunning()
        {
            return Process.GetProcessesByName("nothing-os").Length > 0;
        }

        public static void RunInstall(
            string installDir,
            bool createDesktopShortcut,
            bool autoStart,
            bool launchAfter,
            Action<int, string> onProgress)
        {
            Action<int, string> report = (pct, msg) =>
            {
                if (onProgress != null) onProgress(pct, msg);
            };

            report(10, "Menyiapkan folder instalasi...");
            Directory.CreateDirectory(installDir);

            string tempZip = Path.Combine(Path.GetTempPath(), "nothing_os_payload_" + Guid.NewGuid().ToString("N") + ".zip");
            try
            {
                report(25, "Mengekstrak paket Nothing Desktop OS...");
                using (Stream res = Assembly.GetExecutingAssembly().GetManifestResourceStream("payload.zip"))
                {
                    if (res == null)
                        throw new InvalidOperationException("Resource payload.zip tidak ditemukan di installer.");
                    using (FileStream fs = File.Create(tempZip))
                        res.CopyTo(fs);
                }

                using (ZipArchive zip = ZipFile.OpenRead(tempZip))
                {
                    int total = Math.Max(1, zip.Entries.Count);
                    int idx = 0;
                    foreach (ZipArchiveEntry entry in zip.Entries)
                    {
                        idx++;
                        string rel = entry.FullName.Replace('/', Path.DirectorySeparatorChar);
                        string destPath = Path.Combine(installDir, rel);
                        string destDir = Path.GetDirectoryName(destPath);
                        if (!string.IsNullOrEmpty(destDir))
                            Directory.CreateDirectory(destDir);
                        if (!string.IsNullOrEmpty(entry.Name))
                            entry.ExtractToFile(destPath, true);
                        int pct = 25 + (int)(idx * 55.0 / total);
                        report(pct, "Menyalin " + entry.Name + "...");
                    }
                }
            }
            finally
            {
                try { if (File.Exists(tempZip)) File.Delete(tempZip); } catch { }
            }

            string exePath = Path.Combine(installDir, Program.AppExe);
            string icoPath = Path.Combine(installDir, "nothing-os.ico");

            // Save self copy for clean uninstall from Windows Settings -> Installed Apps
            report(84, "Mendaftarkan aplikasi & uninstaller...");
            string selfSrc = Assembly.GetExecutingAssembly().Location;
            string uninstallerPath = Path.Combine(installDir, "Uninstall-NothingDesktopOS.exe");
            try
            {
                if (!string.Equals(Path.GetFullPath(selfSrc), Path.GetFullPath(uninstallerPath), StringComparison.OrdinalIgnoreCase))
                    File.Copy(selfSrc, uninstallerPath, true);
            }
            catch { }

            string startMenuDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                Program.AppName);
            Directory.CreateDirectory(startMenuDir);
            CreateShortcut(Path.Combine(startMenuDir, Program.AppName + ".lnk"), exePath, installDir, icoPath, "Nothing Desktop OS Shell");
            CreateShortcut(
                Path.Combine(startMenuDir, "Uninstall " + Program.AppName + ".lnk"),
                uninstallerPath,
                installDir,
                icoPath,
                "Hapus Nothing Desktop OS",
                "--uninstall --dir=\"" + installDir + "\"");

            if (createDesktopShortcut)
            {
                report(90, "Membuat shortcut di Desktop...");
                string desk = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
                CreateShortcut(Path.Combine(desk, Program.AppName + ".lnk"), exePath, installDir, icoPath, "Nothing Desktop OS Shell");
            }

            using (RegistryKey runKey = Registry.CurrentUser.OpenSubKey(Program.RunKeyPath, true))
            {
                if (runKey != null)
                {
                    if (autoStart) runKey.SetValue(Program.AppName, "\"" + exePath + "\"");
                    else runKey.DeleteValue(Program.AppName, false);
                }
            }

            using (RegistryKey uk = Registry.CurrentUser.CreateSubKey(Program.UninstallKeyPath))
            {
                if (uk != null)
                {
                    uk.SetValue("DisplayName", Program.AppName);
                    uk.SetValue("DisplayVersion", Program.AppVersion);
                    uk.SetValue("Publisher", "Nothing Desktop OS");
                    uk.SetValue("InstallLocation", installDir);
                    uk.SetValue("DisplayIcon", File.Exists(icoPath) ? icoPath : exePath);
                    uk.SetValue("UninstallString", "\"" + uninstallerPath + "\" --uninstall --dir=\"" + installDir + "\"");
                    uk.SetValue("NoModify", 1, RegistryValueKind.DWord);
                    uk.SetValue("NoRepair", 1, RegistryValueKind.DWord);
                }
            }

            report(100, "Selesai! Nothing Desktop OS siap dipakai.");
            if (launchAfter && File.Exists(exePath))
            {
                ProcessStartInfo psi = new ProcessStartInfo(exePath)
                {
                    WorkingDirectory = installDir,
                    UseShellExecute = true
                };
                Process.Start(psi);
            }
        }

        public static void RunUninstall(string installDir, bool showDialog)
        {
            if (showDialog)
            {
                DialogResult res = MessageBox.Show(
                    "Hapus Nothing Desktop OS dari komputer ini?\n\nPastikan aplikasi sudah ditutup dulu (Ctrl+Alt+Q).",
                    "Uninstall " + Program.AppName,
                    MessageBoxButtons.YesNo,
                    MessageBoxIcon.Question);
                if (res != DialogResult.Yes) return;
            }

            if (IsProcessRunning())
            {
                if (showDialog)
                    MessageBox.Show(
                        "Nothing Desktop OS masih berjalan.\nTekan Ctrl+Alt+Q untuk menutupnya dulu, lalu coba uninstall lagi.",
                        Program.AppName,
                        MessageBoxButtons.OK,
                        MessageBoxIcon.Information);
                return;
            }

            try
            {
                string deskLnk = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                    Program.AppName + ".lnk");
                if (File.Exists(deskLnk)) File.Delete(deskLnk);

                string startMenuDir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                    Program.AppName);
                if (Directory.Exists(startMenuDir)) Directory.Delete(startMenuDir, true);

                using (RegistryKey runKey = Registry.CurrentUser.OpenSubKey(Program.RunKeyPath, true))
                {
                    if (runKey != null) runKey.DeleteValue(Program.AppName, false);
                }
                Registry.CurrentUser.DeleteSubKeyTree(Program.UninstallKeyPath, false);

                // Delete install dir after this process exits via cmd timeout
                string cmdArgs = "/C ping 127.0.0.1 -n 2 > nul & rmdir /S /Q \"" + installDir + "\"";
                ProcessStartInfo psi = new ProcessStartInfo("cmd.exe", cmdArgs)
                {
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden,
                    UseShellExecute = false
                };
                Process.Start(psi);

                if (showDialog)
                    MessageBox.Show("Nothing Desktop OS berhasil dihapus.", Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
            catch (Exception ex)
            {
                if (showDialog)
                    MessageBox.Show("Gagal menghapus: " + ex.Message, Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        private static void CreateShortcut(string lnkPath, string targetPath, string workDir, string iconPath, string desc, string arguments = "")
        {
            Type shellType = Type.GetTypeFromProgID("WScript.Shell");
            if (shellType == null) return;
            dynamic shell = Activator.CreateInstance(shellType);
            dynamic shortcut = shell.CreateShortcut(lnkPath);
            shortcut.TargetPath = targetPath;
            shortcut.WorkingDirectory = workDir;
            shortcut.Description = desc;
            if (!string.IsNullOrEmpty(arguments))
                shortcut.Arguments = arguments;
            if (!string.IsNullOrEmpty(iconPath) && File.Exists(iconPath))
                shortcut.IconLocation = iconPath + ",0";
            shortcut.Save();
        }
    }

    class SetupForm : Form
    {
        private readonly Color BgBlack = Color.FromArgb(5, 5, 6);
        private readonly Color CardDark = Color.FromArgb(14, 14, 18);
        private readonly Color BorderSubtle = Color.FromArgb(38, 38, 46);
        private readonly Color NothingRed = Color.FromArgb(215, 25, 33);
        private readonly Color TextWhite = Color.FromArgb(250, 250, 252);
        private readonly Color TextMuted = Color.FromArgb(156, 163, 175);

        private TextBox txtDir;
        private CheckBox chkDesktop;
        private CheckBox chkStartup;
        private CheckBox chkLaunch;
        private ProgressBar bar;
        private Label lblStatus;
        private Button btnInstall;
        private Button btnBrowse;
        private bool isDragging;
        private Point dragStart;

        [DllImport("gdi32.dll")]
        static extern IntPtr CreateRoundRectRgn(int l, int t, int r, int b, int w, int h);

        public SetupForm(string defaultDir)
        {
            Text = Program.AppName + " — Setup";
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.CenterScreen;
            ClientSize = new Size(560, 440);
            BackColor = BgBlack;
            DoubleBuffered = true;

            try
            {
                Region = Region.FromHrgn(CreateRoundRectRgn(0, 0, Width + 1, Height + 1, 24, 24));
            }
            catch { }

            MouseDown += (s, e) => { if (e.Button == MouseButtons.Left) { isDragging = true; dragStart = e.Location; } };
            MouseMove += (s, e) => { if (isDragging) Location = new Point(Left + e.X - dragStart.X, Top + e.Y - dragStart.Y); };
            MouseUp += (s, e) => { isDragging = false; };

            Paint += OnCardPaint;

            // Close X button
            Button btnClose = new Button
            {
                Text = "×",
                Size = new Size(34, 34),
                Location = new Point(Width - 48, 16),
                FlatStyle = FlatStyle.Flat,
                ForeColor = TextMuted,
                BackColor = CardDark,
                Font = new Font("Segoe UI", 13f, FontStyle.Bold),
                Cursor = Cursors.Hand
            };
            btnClose.FlatAppearance.BorderColor = BorderSubtle;
            btnClose.FlatAppearance.MouseOverBackColor = NothingRed;
            btnClose.Click += (s, e) => Close();
            Controls.Add(btnClose);

            // Eyebrow
            Label lblEyebrow = new Label
            {
                Text = "NOTHING DESKTOP OS  ·  SETUP v" + Program.AppVersion,
                ForeColor = NothingRed,
                Font = new Font("Consolas", 8.5f, FontStyle.Bold),
                Location = new Point(44, 28),
                AutoSize = true
            };
            Controls.Add(lblEyebrow);

            // Title
            Label lblTitle = new Label
            {
                Text = "Pasang Nothing Desktop OS",
                ForeColor = TextWhite,
                Font = new Font("Segoe UI", 21f, FontStyle.Bold),
                Location = new Point(28, 52),
                AutoSize = true
            };
            Controls.Add(lblTitle);

            Label lblSub = new Label
            {
                Text = "Shell desktop ringan (<25 MB RAM) untuk Windows 10 & 11. Berisi aplikasi native dan 67 ikon SVG asli.",
                ForeColor = TextMuted,
                Font = new Font("Segoe UI", 9.5f),
                Location = new Point(30, 96),
                Size = new Size(496, 38)
            };
            Controls.Add(lblSub);

            // Path section
            Label lblPath = new Label
            {
                Text = "LOKASI INSTALASI",
                ForeColor = TextMuted,
                Font = new Font("Consolas", 8f, FontStyle.Bold),
                Location = new Point(30, 148),
                AutoSize = true
            };
            Controls.Add(lblPath);

            txtDir = new TextBox
            {
                Text = defaultDir,
                Location = new Point(30, 170),
                Size = new Size(412, 28),
                BackColor = CardDark,
                ForeColor = TextWhite,
                BorderStyle = BorderStyle.FixedSingle,
                Font = new Font("Consolas", 9.5f)
            };
            Controls.Add(txtDir);

            btnBrowse = new Button
            {
                Text = "UBAH",
                Location = new Point(450, 168),
                Size = new Size(80, 28),
                FlatStyle = FlatStyle.Flat,
                BackColor = CardDark,
                ForeColor = TextWhite,
                Font = new Font("Consolas", 8.5f, FontStyle.Bold),
                Cursor = Cursors.Hand
            };
            btnBrowse.FlatAppearance.BorderColor = BorderSubtle;
            btnBrowse.Click += (s, e) =>
            {
                using (FolderBrowserDialog fbd = new FolderBrowserDialog())
                {
                    fbd.SelectedPath = txtDir.Text;
                    if (fbd.ShowDialog() == DialogResult.OK)
                        txtDir.Text = fbd.SelectedPath;
                }
            };
            Controls.Add(btnBrowse);

            // Options
            chkDesktop = MakeCheck("Buat shortcut di Desktop", true, 30, 220);
            chkStartup = MakeCheck("Jalankan otomatis saat Windows nyala", false, 30, 250);
            chkLaunch = MakeCheck("Langsung buka Nothing Desktop OS setelah selesai", true, 30, 280);
            Controls.Add(chkDesktop);
            Controls.Add(chkStartup);
            Controls.Add(chkLaunch);

            // Status & progress
            lblStatus = new Label
            {
                Text = "Siap dipasang. Tidak butuh hak admin.",
                ForeColor = TextMuted,
                Font = new Font("Consolas", 8.5f),
                Location = new Point(30, 326),
                Size = new Size(500, 20)
            };
            Controls.Add(lblStatus);

            bar = new ProgressBar
            {
                Location = new Point(30, 350),
                Size = new Size(500, 10),
                Minimum = 0,
                Maximum = 100,
                Value = 0,
                Style = ProgressBarStyle.Continuous
            };
            Controls.Add(bar);

            // Install button (Binary Flip white + red border)
            btnInstall = new Button
            {
                Text = "PASANG SEKARANG",
                Location = new Point(30, 378),
                Size = new Size(500, 42),
                FlatStyle = FlatStyle.Flat,
                BackColor = Color.White,
                ForeColor = Color.Black,
                Font = new Font("Consolas", 10.5f, FontStyle.Bold),
                Cursor = Cursors.Hand
            };
            btnInstall.FlatAppearance.BorderColor = NothingRed;
            btnInstall.FlatAppearance.BorderSize = 1;
            btnInstall.Click += OnInstallClick;
            Controls.Add(btnInstall);
        }

        private CheckBox MakeCheck(string text, bool isChecked, int x, int y)
        {
            return new CheckBox
            {
                Text = text,
                Checked = isChecked,
                ForeColor = TextWhite,
                BackColor = BgBlack,
                Font = new Font("Segoe UI", 9.5f),
                Location = new Point(x, y),
                AutoSize = true,
                Cursor = Cursors.Hand
            };
        }

        private void OnCardPaint(object sender, PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            using (Pen pen = new Pen(BorderSubtle, 1.5f))
            {
                e.Graphics.DrawRectangle(pen, 0, 0, Width - 1, Height - 1);
            }
            using (SolidBrush red = new SolidBrush(NothingRed))
            {
                e.Graphics.FillEllipse(red, 30, 31, 8, 8);
            }
        }

        private async void OnInstallClick(object sender, EventArgs e)
        {
            if (InstallerEngine.IsProcessRunning())
            {
                MessageBox.Show(
                    "Nothing Desktop OS sedang berjalan.\nTekan Ctrl+Alt+Q untuk menutupnya dulu, lalu klik Pasang Sekarang lagi.",
                    Program.AppName,
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Information);
                return;
            }

            string targetDir = txtDir.Text.Trim();
            if (string.IsNullOrWhiteSpace(targetDir))
            {
                MessageBox.Show("Pilih lokasi folder instalasi dulu.", Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }

            bool makeDesk = chkDesktop.Checked;
            bool makeStart = chkStartup.Checked;
            bool launchNow = chkLaunch.Checked;

            btnInstall.Enabled = false;
            btnBrowse.Enabled = false;
            txtDir.Enabled = false;
            chkDesktop.Enabled = false;
            chkStartup.Enabled = false;
            chkLaunch.Enabled = false;

            try
            {
                await Task.Run(() =>
                {
                    InstallerEngine.RunInstall(targetDir, makeDesk, makeStart, launchNow, (pct, msg) =>
                    {
                        if (!IsDisposed)
                        {
                            BeginInvoke((Action)(() =>
                            {
                                bar.Value = Math.Max(0, Math.Min(100, pct));
                                lblStatus.Text = msg;
                            }));
                        }
                    });
                });

                btnInstall.Text = "SELESAI · TUTUP";
                btnInstall.Enabled = true;
                btnInstall.Click -= OnInstallClick;
                btnInstall.Click += (s2, e2) => Close();
            }
            catch (Exception ex)
            {
                lblStatus.Text = "Gagal: " + ex.Message;
                btnInstall.Enabled = true;
                btnBrowse.Enabled = true;
                txtDir.Enabled = true;
                MessageBox.Show("Gagal memasang:\n" + ex.Message, Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }
    }
}
