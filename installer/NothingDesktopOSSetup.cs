using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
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
        public const string AppVersion = "1.2.10";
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
                    InstallerEngine.RunInstall(installDir, true, true, false, null);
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
        [DllImport("gdi32.dll", CharSet = CharSet.Unicode)]
        static extern int AddFontResourceW(string lpszFilename);

        [DllImport("user32.dll", CharSet = CharSet.Auto)]
        static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam, uint fuFlags, uint uTimeout, out IntPtr lpdwResult);

        private const uint WM_FONTCHANGE = 0x001D;
        private static readonly IntPtr HWND_BROADCAST = new IntPtr(0xffff);

        private static readonly string[,] BundledFonts = {
            { "Ndot-47.otf", "NDOT 47 (inspired by NOTHING) (OpenType)" },
            { "Geist-Variable.ttf", "Geist (TrueType)" },
            { "GeistMono-Variable.ttf", "Geist Mono (TrueType)" },
            { "Newsreader-Variable.ttf", "Newsreader (TrueType)" }
        };

        private static void InstallBundledFonts(string installDir, Action<int, string, string> report)
        {
            string srcDir = Path.Combine(installDir, "assets", "fonts");
            if (!Directory.Exists(srcDir)) return;

            string userFontsDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Microsoft", "Windows", "Fonts");
            Directory.CreateDirectory(userFontsDir);

            bool anyAdded = false;
            using (RegistryKey fk = Registry.CurrentUser.CreateSubKey(@"Software\Microsoft\Windows NT\CurrentVersion\Fonts"))
            {
                int total = BundledFonts.GetLength(0);
                for (int i = 0; i < total; i++)
                {
                    string file = BundledFonts[i, 0];
                    string regName = BundledFonts[i, 1];
                    string src = Path.Combine(srcDir, file);
                    if (!File.Exists(src)) continue;

                    string dest = Path.Combine(userFontsDir, file);
                    report(82 + i * 2, "MEMASANG FONT NOTHING OS  ·  " + (i + 1) + " / " + total, file);
                    try
                    {
                        File.Copy(src, dest, true);
                    }
                    catch (IOException)
                    {
                        // Font may already be loaded/locked by the running installer or shell
                    }
                    if (File.Exists(dest))
                    {
                        if (fk != null) fk.SetValue(regName, dest, RegistryValueKind.String);
                        try { AddFontResourceW(dest); anyAdded = true; } catch { }
                    }
                }
            }
            if (anyAdded)
            {
                IntPtr res;
                SendMessageTimeout(HWND_BROADCAST, WM_FONTCHANGE, IntPtr.Zero, IntPtr.Zero, 2, 1000, out res);
            }
        }

        public static bool IsProcessRunning()
        {
            return Process.GetProcessesByName("nothing-os").Length > 0;
        }

        public static bool IsAlreadyInstalled(string installDir)
        {
            return File.Exists(Path.Combine(installDir, Program.AppExe));
        }

        public static void RunInstall(
            string installDir,
            bool createDesktopShortcut,
            bool autoStart,
            bool launchAfter,
            Action<int, string, string> onProgress)
        {
            Action<int, string, string> report = (pct, head, detail) =>
            {
                if (onProgress != null) onProgress(pct, head, detail);
            };

            report(6, "MENYIAPKAN FOLDER INSTALASI", installDir);
            Directory.CreateDirectory(installDir);

            string tempZip = Path.Combine(Path.GetTempPath(), "nothing_os_payload_" + Guid.NewGuid().ToString("N") + ".zip");
            try
            {
                report(16, "MENGEKSTRAK PAKET UTAMA", "payload.zip");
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
                    int iconIdx = 0;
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
                        int pct = 18 + (int)(idx * 64.0 / total);
                        if (entry.FullName.EndsWith(".svg", StringComparison.OrdinalIgnoreCase))
                        {
                            iconIdx++;
                            report(pct, "MENYALIN 67 IKON SVG ASLI  ·  " + iconIdx + " / 67", "assets/icons/" + entry.Name);
                        }
                        else if (!string.IsNullOrEmpty(entry.Name))
                        {
                            report(pct, "MENGEKSTRAK BERKAS INTI", entry.Name);
                        }
                    }
                }
            }
            finally
            {
                try { if (File.Exists(tempZip)) File.Delete(tempZip); } catch { }
            }

            string exePath = Path.Combine(installDir, Program.AppExe);
            string icoPath = Path.Combine(installDir, "nothing-os.ico");

            InstallBundledFonts(installDir, report);

            report(90, "MENDAFTARKAN SHORTCUT & UNINSTALLER", "Start Menu & Installed Apps");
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
                report(94, "MEMBUAT SHORTCUT DESKTOP", Program.AppName + ".lnk");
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

            // Register zero-delay ONLOGON Scheduled Task & disable Explorer's artificial 10s
            // StartupDelayInMSec so DOTS.OS launches immediately when Windows logs in.
            ConfigureInstantLogonTask(exePath, autoStart);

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

            report(100, "INSTALASI SELESAI", "Nothing Desktop OS siap dipakai.");
            if (launchAfter && File.Exists(exePath))
                LaunchApp(installDir);
        }

        public static void ConfigureInstantLogonTask(string exePath, bool enable)
        {
            const string taskName = "NothingDesktopOS_InstantLaunch";
            try
            {
                string args = enable
                    ? "/Create /TN \"" + taskName + "\" /TR \"\\\"" + exePath + "\\\"\" /SC ONLOGON /RL HIGHEST /F"
                    : "/Delete /TN \"" + taskName + "\" /F";
                ProcessStartInfo psi = new ProcessStartInfo("schtasks.exe", args)
                {
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden,
                    UseShellExecute = false
                };
                int exitCode = -1;
                using (Process p = Process.Start(psi))
                {
                    if (p != null) { p.WaitForExit(3000); exitCode = p.ExitCode; }
                }
                if (enable && exitCode != 0)
                {
                    ProcessStartInfo fb = new ProcessStartInfo(
                        "schtasks.exe",
                        "/Create /TN \"" + taskName + "\" /TR \"\\\"" + exePath + "\\\"\" /SC ONLOGON /F")
                    {
                        CreateNoWindow = true,
                        WindowStyle = ProcessWindowStyle.Hidden,
                        UseShellExecute = false
                    };
                    using (Process p2 = Process.Start(fb))
                    {
                        if (p2 != null) p2.WaitForExit(3000);
                    }
                }
            }
            catch { }

            if (enable)
            {
                try
                {
                    using (RegistryKey ser = Registry.CurrentUser.CreateSubKey(
                        @"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize"))
                    {
                        if (ser != null) ser.SetValue("StartupDelayInMSec", 0, RegistryValueKind.DWord);
                    }
                }
                catch { }
            }
        }

        public static void LaunchApp(string installDir)
        {
            string exePath = Path.Combine(installDir, Program.AppExe);
            if (!File.Exists(exePath)) return;
            ProcessStartInfo psi = new ProcessStartInfo(exePath)
            {
                WorkingDirectory = installDir,
                UseShellExecute = true
            };
            Process.Start(psi);
        }

        public static bool RunUninstall(string installDir, bool showDialog)
        {
            if (showDialog)
            {
                DialogResult res = MessageBox.Show(
                    "Hapus Nothing Desktop OS dari komputer ini?\n\nPastikan aplikasi sudah ditutup dulu (Ctrl+Alt+Q).",
                    "Uninstall " + Program.AppName,
                    MessageBoxButtons.YesNo,
                    MessageBoxIcon.Question);
                if (res != DialogResult.Yes) return false;
            }

            if (IsProcessRunning())
            {
                if (showDialog)
                    MessageBox.Show(
                        "Nothing Desktop OS masih berjalan.\nTekan Ctrl+Alt+Q untuk menutupnya dulu, lalu coba uninstall lagi.",
                        Program.AppName,
                        MessageBoxButtons.OK,
                        MessageBoxIcon.Information);
                return false;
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
                ConfigureInstantLogonTask("", false);
                Registry.CurrentUser.DeleteSubKeyTree(Program.UninstallKeyPath, false);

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
                return true;
            }
            catch (Exception ex)
            {
                if (showDialog)
                    MessageBox.Show("Gagal menghapus: " + ex.Message, Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Error);
                return false;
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

    enum SetupState { Setup, Installing, Complete, Existing }

    class SetupForm : Form
    {
        // Exact Nothing OS 5.0 palette matching FigCraft Page 18
        private readonly Color BgCanvas = Color.FromArgb(5, 5, 6);
        private readonly Color BrandPanelBg = Color.FromArgb(11, 11, 15);
        private readonly Color CardBg = Color.FromArgb(17, 17, 22);
        private readonly Color CardHover = Color.FromArgb(24, 24, 32);
        private readonly Color AlertBg = Color.FromArgb(20, 13, 14);
        private readonly Color BorderSubtle = Color.FromArgb(38, 38, 46);
        private readonly Color BorderLight = Color.FromArgb(62, 62, 72);
        private readonly Color NothingRed = Color.FromArgb(215, 25, 33);
        private readonly Color NothingGreen = Color.FromArgb(34, 197, 94);
        private readonly Color TextWhite = Color.FromArgb(250, 250, 252);
        private readonly Color TextSecondary = Color.FromArgb(161, 161, 170);
        private readonly Color TextMuted = Color.FromArgb(113, 113, 122);
        private readonly Color DotOff = Color.FromArgb(39, 39, 42);

        private readonly Font fNdotEmblem;
        private readonly Font fNdotBig;
        private readonly Font fSerifTitle;
        private readonly Font fSerifBrand;
        private readonly Font fSans;
        private readonly Font fSansBold;
        private readonly Font fSansSmall;
        private readonly Font fMono;
        private readonly Font fMonoBold;
        private readonly Font fMonoSmall;

        private SetupState state = SetupState.Setup;
        private string installDir;
        private bool optDesktop = true;
        private bool optStartup = true;
        private bool optLaunch = true;
        private int progressPct = 0;
        private string progressHead = "MENYIAPKAN BERKAS...";
        private string progressDetail = "nothing-os.exe";
        private bool exeExtracted = false;
        private bool regDone = false;

        private string hoverId = "";
        private bool isDragging = false;
        private Point dragStart;

        // Interactive hitboxes (760 x 500 layout matching FigCraft Page 18)
        private readonly Rectangle rClose = new Rectangle(712, 20, 28, 28);
        private readonly Rectangle rBrowse = new Rectangle(662, 164, 66, 28);
        private readonly Rectangle rTgDesk = new Rectangle(296, 218, 440, 50);
        private readonly Rectangle rTgStart = new Rectangle(296, 277, 440, 50);
        private readonly Rectangle rTgLaunch = new Rectangle(296, 336, 440, 50);
        private readonly Rectangle rInstallBtn = new Rectangle(296, 412, 440, 52);

        private readonly Rectangle rDoneLaunch = new Rectangle(296, 412, 310, 52);
        private readonly Rectangle rDoneClose = new Rectangle(618, 412, 118, 52);

        private readonly Rectangle rExUpdate = new Rectangle(296, 272, 440, 54);
        private readonly Rectangle rExUninstall = new Rectangle(296, 336, 440, 54);
        private readonly Rectangle rExCancel = new Rectangle(296, 416, 440, 44);

        [DllImport("gdi32.dll")]
        static extern IntPtr CreateRoundRectRgn(int l, int t, int r, int b, int w, int h);

        public SetupForm(string defaultDir)
        {
            installDir = defaultDir;
            Text = Program.AppName + " — Setup";
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.CenterScreen;
            ClientSize = new Size(760, 500);
            BackColor = BgCanvas;
            DoubleBuffered = true;
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.OptimizedDoubleBuffer, true);

            fNdotEmblem = LoadFont("NDOT 47 (inspired by NOTHING)", 54f, FontStyle.Regular, "Consolas", FontStyle.Bold);
            fNdotBig = LoadFont("NDOT 47 (inspired by NOTHING)", 68f, FontStyle.Regular, "Consolas", FontStyle.Bold);
            fSerifTitle = LoadFont("Newsreader", 26f, FontStyle.Regular, "Georgia", FontStyle.Regular);
            fSerifBrand = LoadFont("Newsreader", 17f, FontStyle.Regular, "Georgia", FontStyle.Regular);
            fSans = LoadFont("Geist", 10.5f, FontStyle.Regular, "Segoe UI", FontStyle.Regular);
            fSansBold = LoadFont("Geist", 11f, FontStyle.Bold, "Segoe UI", FontStyle.Bold);
            fSansSmall = LoadFont("Geist", 9f, FontStyle.Regular, "Segoe UI", FontStyle.Regular);
            fMono = LoadFont("Geist Mono", 9f, FontStyle.Regular, "Consolas", FontStyle.Regular);
            fMonoBold = LoadFont("Geist Mono", 9.5f, FontStyle.Bold, "Consolas", FontStyle.Bold);
            fMonoSmall = LoadFont("Geist Mono", 8f, FontStyle.Bold, "Consolas", FontStyle.Bold);

            try { Region = Region.FromHrgn(CreateRoundRectRgn(0, 0, Width + 1, Height + 1, 28, 28)); } catch { }

            if (InstallerEngine.IsAlreadyInstalled(installDir) || InstallerEngine.IsProcessRunning())
                state = SetupState.Existing;

            MouseDown += OnFormMouseDown;
            MouseMove += OnFormMouseMove;
            MouseUp += OnFormMouseUp;
        }

        private static Font LoadFont(string preferred, float size, FontStyle style, string fallback, FontStyle fbStyle)
        {
            try
            {
                Font f = new Font(preferred, size, style, GraphicsUnit.Point);
                if (string.Equals(f.Name, preferred, StringComparison.OrdinalIgnoreCase))
                    return f;
                f.Dispose();
            }
            catch { }
            return new Font(fallback, size, fbStyle, GraphicsUnit.Point);
        }

        private string HitTest(Point pt)
        {
            if (rClose.Contains(pt)) return "close";
            if (state == SetupState.Setup)
            {
                if (rBrowse.Contains(pt)) return "browse";
                if (rTgDesk.Contains(pt)) return "tg_desk";
                if (rTgStart.Contains(pt)) return "tg_start";
                if (rTgLaunch.Contains(pt)) return "tg_launch";
                if (rInstallBtn.Contains(pt)) return "install";
            }
            else if (state == SetupState.Complete)
            {
                if (rDoneLaunch.Contains(pt)) return "done_launch";
                if (rDoneClose.Contains(pt)) return "close";
            }
            else if (state == SetupState.Existing)
            {
                if (rExUpdate.Contains(pt)) return "ex_update";
                if (rExUninstall.Contains(pt)) return "ex_uninstall";
                if (rExCancel.Contains(pt)) return "close";
            }
            return "";
        }

        private void OnFormMouseMove(object sender, MouseEventArgs e)
        {
            if (isDragging)
            {
                Location = new Point(Left + e.X - dragStart.X, Top + e.Y - dragStart.Y);
                return;
            }
            string hit = HitTest(e.Location);
            Cursor = string.IsNullOrEmpty(hit) ? Cursors.Default : Cursors.Hand;
            if (hit != hoverId)
            {
                hoverId = hit;
                Invalidate();
            }
        }

        private void OnFormMouseUp(object sender, MouseEventArgs e)
        {
            isDragging = false;
        }

        private void OnFormMouseDown(object sender, MouseEventArgs e)
        {
            if (e.Button != MouseButtons.Left) return;
            string hit = HitTest(e.Location);
            if (string.IsNullOrEmpty(hit))
            {
                isDragging = true;
                dragStart = e.Location;
                return;
            }
            HandleClick(hit);
        }

        private void HandleClick(string id)
        {
            if (id == "close") { Close(); return; }
            if (id == "browse")
            {
                using (FolderBrowserDialog fbd = new FolderBrowserDialog())
                {
                    fbd.SelectedPath = installDir;
                    if (fbd.ShowDialog(this) == DialogResult.OK && !string.IsNullOrWhiteSpace(fbd.SelectedPath))
                    {
                        installDir = fbd.SelectedPath;
                        Invalidate();
                    }
                }
                return;
            }
            if (id == "tg_desk") { optDesktop = !optDesktop; Invalidate(); return; }
            if (id == "tg_start") { optStartup = !optStartup; Invalidate(); return; }
            if (id == "tg_launch") { optLaunch = !optLaunch; Invalidate(); return; }
            if (id == "install" || id == "ex_update") { StartInstall(); return; }
            if (id == "done_launch") { InstallerEngine.LaunchApp(installDir); Close(); return; }
            if (id == "ex_uninstall")
            {
                if (InstallerEngine.RunUninstall(installDir, true))
                    Close();
                return;
            }
        }

        private async void StartInstall()
        {
            if (InstallerEngine.IsProcessRunning())
            {
                state = SetupState.Existing;
                Invalidate();
                MessageBox.Show(
                    "Nothing Desktop OS sedang berjalan.\nTekan Ctrl+Alt+Q untuk menutupnya dulu, lalu klik Pasang / Perbarui lagi.",
                    Program.AppName,
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Information);
                return;
            }

            state = SetupState.Installing;
            progressPct = 0;
            exeExtracted = false;
            regDone = false;
            progressHead = "MEMULAI INSTALASI...";
            progressDetail = "payload.zip";
            Invalidate();

            string dir = installDir;
            bool desk = optDesktop;
            bool start = optStartup;
            bool autoLaunch = optLaunch;

            try
            {
                await Task.Run(() =>
                {
                    InstallerEngine.RunInstall(dir, desk, start, false, (pct, head, detail) =>
                    {
                        if (IsDisposed) return;
                        BeginInvoke((Action)(() =>
                        {
                            progressPct = Math.Max(0, Math.Min(100, pct));
                            progressHead = head;
                            progressDetail = detail;
                            if (pct >= 20) exeExtracted = true;
                            if (pct >= 90) regDone = true;
                            Invalidate();
                        }));
                    });
                });

                progressPct = 100;
                state = SetupState.Complete;
                Invalidate();
                if (autoLaunch)
                {
                    InstallerEngine.LaunchApp(dir);
                }
            }
            catch (Exception ex)
            {
                state = SetupState.Setup;
                Invalidate();
                MessageBox.Show("Gagal memasang:\n" + ex.Message, Program.AppName, MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;

            // Main outer background
            g.Clear(BgCanvas);

            DrawLeftBrandPanel(g);
            DrawTopBar(g);

            switch (state)
            {
                case SetupState.Setup: DrawSetupState(g); break;
                case SetupState.Installing: DrawInstallingState(g); break;
                case SetupState.Complete: DrawCompleteState(g); break;
                case SetupState.Existing: DrawExistingState(g); break;
            }

            // Outer hairline border
            using (GraphicsPath outer = RoundRect(new Rectangle(0, 0, Width - 1, Height - 1), 26))
            using (Pen pen = new Pen(Color.FromArgb(46, 255, 255, 255), 1.3f))
            {
                g.DrawPath(pen, outer);
            }
        }

        private void DrawLeftBrandPanel(Graphics g)
        {
            Rectangle left = new Rectangle(0, 0, 272, Height);
            using (SolidBrush bg = new SolidBrush(BrandPanelBg)) g.FillRectangle(bg, left);
            using (Pen div = new Pen(Color.FromArgb(24, 255, 255, 255), 1f)) g.DrawLine(div, 272, 0, 272, Height);

            // Subtle coordinate dot grid
            using (SolidBrush dot = new SolidBrush(Color.FromArgb(22, 255, 255, 255)))
            {
                for (int gx = 28; gx < 260; gx += 36)
                    for (int gy = 28; gy < 488; gy += 36)
                        g.FillEllipse(dot, gx, gy, 2.5f, 2.5f);
            }

            // Status pill
            string pillText = "SIAP PASANG";
            Color pillDot = NothingGreen;
            string emblemGlyph = "N";
            string subTag = "SETUP v" + Program.AppVersion;

            if (state == SetupState.Installing) { pillText = "MEMASANG..."; pillDot = NothingRed; subTag = "MENYALIN BERKAS"; }
            else if (state == SetupState.Complete) { pillText = "SIAP DIPAKAI"; pillDot = NothingGreen; emblemGlyph = "✓"; subTag = "INSTALASI SELESAI"; }
            else if (state == SetupState.Existing) { pillText = "SUDAH ADA"; pillDot = NothingRed; subTag = "TERPASANG v" + Program.AppVersion; }

            Rectangle sp = new Rectangle(24, 24, 148, 26);
            FillRound(g, sp, 13, CardBg, BorderSubtle, 1f);
            using (SolidBrush sb = new SolidBrush(pillDot)) g.FillEllipse(sb, 36, 33, 7, 7);
            DrawText(g, pillText, fMonoSmall, TextWhite, new Rectangle(49, 24, 118, 26), StringAlignment.Near, StringAlignment.Center);

            // Center emblem
            Rectangle em = new Rectangle(76, 136, 120, 120);
            FillRound(g, em, 30, BgCanvas, Color.FromArgb(52, 255, 255, 255), 1.4f);
            DrawText(g, emblemGlyph, fNdotEmblem, TextWhite, new Rectangle(76, 140, 120, 116), StringAlignment.Center, StringAlignment.Center);
            using (SolidBrush red = new SolidBrush(NothingRed)) g.FillEllipse(red, 168, 154, 12, 12);

            DrawText(g, "Nothing Desktop OS", fSerifBrand, TextWhite, new Rectangle(24, 276, 224, 30), StringAlignment.Center, StringAlignment.Center);
            DrawText(g, subTag, fMonoSmall, TextMuted, new Rectangle(24, 306, 224, 20), StringAlignment.Center, StringAlignment.Center);

            // Bottom meta card
            Rectangle mc = new Rectangle(24, 388, 224, 88);
            FillRound(g, mc, 16, Color.FromArgb(18, 18, 24), BorderSubtle, 1f);
            DrawText(g, "ASSET      4 FONT + 67 SVG", fMonoSmall, Color.FromArgb(212, 212, 216), new Rectangle(40, 400, 196, 20), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "RAM DIAM   <25 MB", fMonoSmall, Color.FromArgb(212, 212, 216), new Rectangle(40, 422, 196, 20), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "SISTEM     WIN 10 / 11", fMonoSmall, TextMuted, new Rectangle(40, 444, 196, 20), StringAlignment.Near, StringAlignment.Center);
        }

        private void DrawTopBar(Graphics g)
        {
            int activeStep = (state == SetupState.Installing) ? 2 : (state == SetupState.Complete ? 3 : 1);
            string[] labels = { "01 SETUP", "02 INSTALL", "03 SELESAI" };
            int x = 296;
            for (int i = 0; i < 3; i++)
            {
                int w = (i == 0) ? 80 : 88;
                Rectangle pill = new Rectangle(x, 22, w, 24);
                bool act = (i + 1) == activeStep;
                FillRound(g, pill, 12, act ? Color.White : CardBg, act ? NothingRed : BorderSubtle, act ? 1.2f : 1f);
                DrawText(g, labels[i], fMonoSmall, act ? Color.Black : TextMuted, pill, StringAlignment.Center, StringAlignment.Center);
                x += w + 6;
            }

            bool clsHov = hoverId == "close";
            FillRound(g, rClose, 14, clsHov ? NothingRed : CardBg, clsHov ? NothingRed : BorderSubtle, 1f);
            DrawText(g, "×", fSansBold, clsHov ? Color.White : TextSecondary, rClose, StringAlignment.Center, StringAlignment.Center);
        }

        private void DrawSetupState(Graphics g)
        {
            DrawText(g, "Pasang Nothing OS", fSerifTitle, TextWhite, new Rectangle(296, 62, 440, 40), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "Cukup sekali klik. Tidak butuh hak admin dan tidak mengganggu Windows.", fSansSmall, TextSecondary, new Rectangle(296, 102, 440, 22), StringAlignment.Near, StringAlignment.Center);

            DrawText(g, "LOKASI INSTALASI", fMonoSmall, TextMuted, new Rectangle(296, 138, 220, 18), StringAlignment.Near, StringAlignment.Center);
            Rectangle loc = new Rectangle(296, 156, 440, 44);
            FillRound(g, loc, 12, CardBg, BorderSubtle, 1f);
            string dispPath = CompactPath(installDir, 44);
            DrawText(g, dispPath, fMono, Color.FromArgb(228, 228, 231), new Rectangle(310, 156, 344, 44), StringAlignment.Near, StringAlignment.Center);

            bool brwHov = hoverId == "browse";
            FillRound(g, rBrowse, 8, brwHov ? CardHover : Color.FromArgb(28, 28, 36), brwHov ? BorderLight : BorderSubtle, 1f);
            DrawText(g, "UBAH", fMonoSmall, Color.White, rBrowse, StringAlignment.Center, StringAlignment.Center);

            DrawToggleRow(g, rTgDesk, "Shortcut di Desktop", "Akses cepat langsung dari layar utama", optDesktop, hoverId == "tg_desk");
            DrawToggleRow(g, rTgStart, "Jalankan saat Windows nyala", "Otomatis aktif di belakang layar saat login", optStartup, hoverId == "tg_start");
            DrawToggleRow(g, rTgLaunch, "Buka setelah selesai", "Langsung jalankan Nothing Desktop OS", optLaunch, hoverId == "tg_launch");

            bool insHov = hoverId == "install";
            FillRound(g, rInstallBtn, 16, insHov ? Color.FromArgb(238, 238, 240) : Color.White, NothingRed, 1.6f);
            DrawText(g, "PASANG SEKARANG", fMonoBold, Color.Black, rInstallBtn, StringAlignment.Center, StringAlignment.Center);
        }

        private void DrawInstallingState(Graphics g)
        {
            DrawText(g, "Sedang memasang...", fSerifTitle, TextWhite, new Rectangle(296, 62, 440, 40), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, progressPct + "%", fNdotBig, TextWhite, new Rectangle(292, 108, 380, 92), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, progressHead, fMonoSmall, TextSecondary, new Rectangle(296, 206, 440, 20), StringAlignment.Near, StringAlignment.Center);

            // 20-segment LED Dot-Matrix Progress Bar
            Rectangle bar = new Rectangle(296, 234, 440, 28);
            FillRound(g, bar, 14, CardBg, BorderSubtle, 1f);
            int litCount = (int)Math.Round(progressPct * 20.0 / 100.0);
            for (int i = 0; i < 20; i++)
            {
                Color c = DotOff;
                if (i < litCount - 1 || progressPct == 100) c = Color.White;
                else if (i == litCount - 1 && litCount > 0) c = NothingRed;
                int dx = 310 + i * 21;
                using (SolidBrush db = new SolidBrush(c)) g.FillEllipse(db, dx, 242, 12, 12);
            }

            // Live log card
            Rectangle log = new Rectangle(296, 284, 440, 98);
            FillRound(g, log, 16, CardBg, BorderSubtle, 1f);
            DrawText(g, (exeExtracted ? "✓  " : "○  ") + "nothing-os.exe diekstrak", fMono, exeExtracted ? Color.FromArgb(74, 222, 128) : TextMuted, new Rectangle(314, 296, 404, 22), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "●  " + CompactPath(progressDetail, 46), fMono, Color.White, new Rectangle(314, 322, 404, 22), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, (regDone ? "✓  " : "○  ") + "Mendaftarkan shortcut & uninstaller", fMono, regDone ? Color.FromArgb(74, 222, 128) : TextMuted, new Rectangle(314, 348, 404, 22), StringAlignment.Near, StringAlignment.Center);

            // Bottom chips
            string[] chips = { "4 FONT WAJIB", "67 IKON ASLI", "TANPA ADMIN" };
            int cx = 296;
            foreach (string ch in chips)
            {
                Rectangle cr = new Rectangle(cx, 412, 140, 40);
                FillRound(g, cr, 12, CardBg, BorderSubtle, 1f);
                DrawText(g, ch, fMonoSmall, TextSecondary, cr, StringAlignment.Center, StringAlignment.Center);
                cx += 150;
            }
        }

        private void DrawCompleteState(Graphics g)
        {
            DrawText(g, "Siap digunakan.", fSerifTitle, TextWhite, new Rectangle(296, 68, 440, 42), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "Nothing Desktop OS sudah terpasang. Simpan tiga pintasan ini untuk sehari-hari:", fSansSmall, TextSecondary, new Rectangle(296, 114, 440, 38), StringAlignment.Near, StringAlignment.Near);

            string[,] items = {
                { "Win", "Buka Start Menu Nothing (normal saat game)" },
                { "Alt + Space", "Spotlight cepat, cari app & kalkulator" },
                { "Ctrl + Alt + Q", "Keluar & kembalikan taskbar Windows" }
            };
            int y = 172;
            for (int i = 0; i < 3; i++)
            {
                Rectangle row = new Rectangle(296, y, 440, 60);
                FillRound(g, row, 14, CardBg, BorderSubtle, 1f);
                bool hi = i == 0;
                Rectangle kp = new Rectangle(310, y + 14, 134, 32);
                FillRound(g, kp, 8, hi ? Color.White : Color.FromArgb(28, 28, 36), hi ? NothingRed : BorderLight, 1.1f);
                DrawText(g, items[i, 0], fMonoSmall, hi ? Color.Black : Color.White, kp, StringAlignment.Center, StringAlignment.Center);
                DrawText(g, items[i, 1], fSansSmall, Color.FromArgb(212, 212, 216), new Rectangle(456, y, 270, 60), StringAlignment.Near, StringAlignment.Center);
                y += 70;
            }

            bool goHov = hoverId == "done_launch";
            FillRound(g, rDoneLaunch, 16, goHov ? Color.FromArgb(238, 238, 240) : Color.White, NothingRed, 1.6f);
            DrawText(g, "BUKA NOTHING OS", fMonoBold, Color.Black, rDoneLaunch, StringAlignment.Center, StringAlignment.Center);

            bool clHov = hoverId == "close";
            FillRound(g, rDoneClose, 16, clHov ? CardHover : CardBg, clHov ? BorderLight : BorderSubtle, 1f);
            DrawText(g, "TUTUP", fMonoBold, Color.White, rDoneClose, StringAlignment.Center, StringAlignment.Center);
        }

        private void DrawExistingState(Graphics g)
        {
            DrawText(g, "Nothing OS sudah terpasang.", fSerifTitle, TextWhite, new Rectangle(296, 68, 440, 42), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "Pilih perbarui ke versi terbaru atau hapus bersih dari komputer ini.", fSansSmall, TextSecondary, new Rectangle(296, 114, 440, 24), StringAlignment.Near, StringAlignment.Center);

            bool running = InstallerEngine.IsProcessRunning();
            Rectangle al = new Rectangle(296, 158, 440, 88);
            FillRound(g, al, 16, running ? AlertBg : CardBg, running ? NothingRed : BorderSubtle, running ? 1.2f : 1f);
            string alHead = running ? "●  PROSES NOTHING-OS.EXE MASIH BERJALAN" : "●  TERDETEKSI INSTALASI v" + Program.AppVersion;
            string alDesc = running
                ? "Tekan Ctrl+Alt+Q untuk menutup aplikasi dengan aman (taskbar Windows otomatis kembali), lalu lanjutkan."
                : "Folder: " + CompactPath(installDir, 48);
            DrawText(g, alHead, fMonoSmall, running ? NothingRed : NothingGreen, new Rectangle(314, 174, 404, 20), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, alDesc, fSansSmall, Color.FromArgb(228, 228, 231), new Rectangle(314, 198, 404, 40), StringAlignment.Near, StringAlignment.Near);

            bool upHov = hoverId == "ex_update";
            FillRound(g, rExUpdate, 14, upHov ? Color.FromArgb(238, 238, 240) : Color.White, NothingRed, 1.5f);
            DrawText(g, "Perbarui & timpa berkas aplikasi", fSansBold, Color.Black, new Rectangle(316, 272, 360, 54), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "→", fMonoBold, NothingRed, new Rectangle(690, 272, 30, 54), StringAlignment.Center, StringAlignment.Center);

            bool unHov = hoverId == "ex_uninstall";
            FillRound(g, rExUninstall, 14, unHov ? CardHover : CardBg, unHov ? NothingRed : BorderSubtle, 1f);
            DrawText(g, "Hapus bersih Nothing Desktop OS", fSansBold, Color.FromArgb(228, 228, 231), new Rectangle(316, 336, 300, 54), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, "UNINSTALL", fMonoSmall, NothingRed, new Rectangle(620, 336, 100, 54), StringAlignment.Far, StringAlignment.Center);

            bool cnHov = hoverId == "close";
            FillRound(g, rExCancel, 14, cnHov ? CardHover : Color.FromArgb(13, 13, 18), cnHov ? BorderLight : BorderSubtle, 1f);
            DrawText(g, "BATAL", fMonoBold, TextSecondary, rExCancel, StringAlignment.Center, StringAlignment.Center);
        }

        private void DrawToggleRow(Graphics g, Rectangle row, string title, string sub, bool on, bool hov)
        {
            FillRound(g, row, 14, hov ? CardHover : CardBg, hov ? BorderLight : BorderSubtle, 1f);
            DrawText(g, title, fSansBold, Color.White, new Rectangle(row.X + 16, row.Y + 6, row.Width - 88, 20), StringAlignment.Near, StringAlignment.Center);
            DrawText(g, sub, fSansSmall, TextMuted, new Rectangle(row.X + 16, row.Y + 26, row.Width - 88, 18), StringAlignment.Near, StringAlignment.Center);

            Rectangle sw = new Rectangle(row.Right - 60, row.Y + 13, 44, 24);
            FillRound(g, sw, 12, on ? Color.White : Color.FromArgb(28, 28, 36), on ? NothingRed : BorderLight, 1.1f);
            int kx = on ? sw.Right - 20 : sw.X + 4;
            using (SolidBrush kb = new SolidBrush(on ? NothingRed : TextMuted))
                g.FillEllipse(kb, kx, sw.Y + 4, 16, 16);
        }

        private static string CompactPath(string p, int maxLen)
        {
            if (string.IsNullOrEmpty(p) || p.Length <= maxLen) return p;
            return "…" + p.Substring(p.Length - (maxLen - 1));
        }

        private static void FillRound(Graphics g, Rectangle rect, int radius, Color fill, Color stroke, float strokeW)
        {
            using (GraphicsPath path = RoundRect(rect, radius))
            {
                using (SolidBrush b = new SolidBrush(fill)) g.FillPath(b, path);
                using (Pen p = new Pen(stroke, strokeW)) g.DrawPath(p, path);
            }
        }

        private static void DrawText(Graphics g, string text, Font font, Color color, Rectangle rect, StringAlignment h, StringAlignment v)
        {
            using (SolidBrush b = new SolidBrush(color))
            using (StringFormat sf = new StringFormat { Alignment = h, LineAlignment = v, Trimming = StringTrimming.EllipsisCharacter })
            {
                g.DrawString(text, font, b, rect, sf);
            }
        }

        private static GraphicsPath RoundRect(Rectangle bounds, int radius)
        {
            int d = radius * 2;
            var path = new GraphicsPath();
            path.AddArc(bounds.X, bounds.Y, d, d, 180, 90);
            path.AddArc(bounds.Right - d, bounds.Y, d, d, 270, 90);
            path.AddArc(bounds.Right - d, bounds.Bottom - d, d, d, 0, 90);
            path.AddArc(bounds.X, bounds.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }
    }
}
