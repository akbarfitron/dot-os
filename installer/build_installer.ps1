param(
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"

$root = "F:\NOTHING-OS"
if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Get-Content (Join-Path $root "Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "1.1.0"
    }
}
$dist = Join-Path $root "dist"
$stage = Join-Path $dist "_stage"
$srcExe = Join-Path $root "target\release\nothing-os.exe"
$srcIcons = Join-Path $root "assets\icons"
$srcFonts = Join-Path $root "assets\fonts"
$manifestPath = Join-Path $root "installer\app.manifest"
$setupManifestPath = Join-Path $root "installer\setup.manifest"
$icoPath = Join-Path $root "assets\nothing-os.ico"

if (-not (Test-Path $srcExe)) {
    throw "Release binary not found at $srcExe. Run cargo build --release --offline first."
}
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $dist, $stage, (Join-Path $stage "assets\icons"), (Join-Path $stage "assets\fonts") | Out-Null

# 1. Generate clean Nothing OS typographic badge .ico (NDOT/Consolas 'N' + #D71921 dot on #08080B rounded square)
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

public static class NothingIcoBuilder {
    public static void Build(string icoPath) {
        int[] sizes = new int[] { 16, 32, 48, 64, 128, 256 };
        var pngs = new List<byte[]>();
        foreach (int sz in sizes) {
            using (var bmp = new Bitmap(sz, sz, PixelFormat.Format32bppArgb))
            using (var g = Graphics.FromImage(bmp)) {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
                g.Clear(Color.Transparent);

                int r = Math.Max(3, sz / 4);
                using (var path = RoundRect(new Rectangle(0, 0, sz - 1, sz - 1), r))
                using (var bg = new SolidBrush(Color.FromArgb(255, 8, 8, 11)))
                using (var border = new Pen(Color.FromArgb(140, 255, 255, 255), Math.Max(1f, sz / 48f))) {
                    g.FillPath(bg, path);
                    g.DrawPath(border, path);
                }

                float fontSize = sz * 0.50f;
                string fam = "NDOT 47 (inspired by NOTHING)";
                Font font;
                try {
                    font = new Font(fam, fontSize, FontStyle.Regular, GraphicsUnit.Pixel);
                    if (font.Name != fam) font = new Font("Consolas", fontSize, FontStyle.Bold, GraphicsUnit.Pixel);
                } catch {
                    font = new Font("Consolas", fontSize, FontStyle.Bold, GraphicsUnit.Pixel);
                }
                using (font)
                using (var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center })
                using (var white = new SolidBrush(Color.White)) {
                    g.DrawString("N", font, white, new RectangleF(0, sz * 0.04f, sz, sz * 0.96f), sf);
                }

                int dot = Math.Max(3, sz / 6);
                using (var red = new SolidBrush(Color.FromArgb(255, 215, 25, 33))) {
                    g.FillEllipse(red, sz - dot - Math.Max(2, sz / 9), Math.Max(2, sz / 9), dot, dot);
                }

                using (var ms = new MemoryStream()) {
                    bmp.Save(ms, ImageFormat.Png);
                    pngs.Add(ms.ToArray());
                }
            }
        }

        using (var fs = File.Create(icoPath))
        using (var bw = new BinaryWriter(fs)) {
            bw.Write((ushort)0);
            bw.Write((ushort)1);
            bw.Write((ushort)sizes.Length);
            int offset = 6 + sizes.Length * 16;
            for (int i = 0; i < sizes.Length; i++) {
                int sz = sizes[i];
                bw.Write((byte)(sz >= 256 ? 0 : sz));
                bw.Write((byte)(sz >= 256 ? 0 : sz));
                bw.Write((byte)0);
                bw.Write((byte)0);
                bw.Write((ushort)1);
                bw.Write((ushort)32);
                bw.Write((uint)pngs[i].Length);
                bw.Write((uint)offset);
                offset += pngs[i].Length;
            }
            foreach (var p in pngs) bw.Write(p);
        }
    }

    private static GraphicsPath RoundRect(Rectangle bounds, int radius) {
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
"@ -ReferencedAssemblies System.Drawing

[NothingIcoBuilder]::Build($icoPath)
Write-Output "Generated $icoPath"

# 2. Stage release exe, icon, and ALL 67 authentic SVGs from assets\icons
$stagedExe = Join-Path $stage "nothing-os.exe"
Copy-Item -Force $srcExe $stagedExe
Copy-Item -Force $icoPath (Join-Path $stage "nothing-os.ico")
Copy-Item -Force (Join-Path $srcIcons "*.svg") (Join-Path $stage "assets\icons")
$svgCount = (Get-ChildItem (Join-Path $stage "assets\icons") -Filter *.svg).Count
Write-Output "Staged $svgCount authentic SVG icons"
if (Test-Path $srcFonts) {
    Copy-Item -Force (Join-Path $srcFonts "*.*") (Join-Path $stage "assets\fonts")
    $fontCount = (Get-ChildItem (Join-Path $stage "assets\fonts") -File).Count
    Write-Output "Staged $fontCount Nothing OS font files"
}
$srcLogo = Join-Path $root "assets\logo"
if (Test-Path $srcLogo) {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "assets\logo") | Out-Null
    Copy-Item -Force (Join-Path $srcLogo "*.png") (Join-Path $stage "assets\logo")
    $logoCount = (Get-ChildItem (Join-Path $stage "assets\logo") -Filter *.png).Count
    Write-Output "Staged $logoCount DOTS.OS logo files"
}

# 3. Embed nothing-os.ico & manifest into staged nothing-os.exe
Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.Runtime.InteropServices;

public static class IconInjector {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr BeginUpdateResource(string pFileName, bool bDeleteExistingResources);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool UpdateResource(IntPtr hUpdate, IntPtr lpType, IntPtr lpName, ushort wLanguage, byte[] lpData, uint cbData);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool EndUpdateResource(IntPtr hUpdate, bool fDiscard);

    public static void Inject(string exePath, string icoPath, string manPath) {
        byte[] ico = File.ReadAllBytes(icoPath);
        int count = BitConverter.ToUInt16(ico, 4);
        IntPtr h = BeginUpdateResource(exePath, false);
        if (h == IntPtr.Zero) throw new Exception("BeginUpdateResource failed");

        using (var grp = new MemoryStream())
        using (var bw = new BinaryWriter(grp)) {
            bw.Write((ushort)0);
            bw.Write((ushort)1);
            bw.Write((ushort)count);
            for (int i = 0; i < count; i++) {
                int entryOff = 6 + i * 16;
                byte w = ico[entryOff];
                byte ht = ico[entryOff + 1];
                byte cc = ico[entryOff + 2];
                byte res = ico[entryOff + 3];
                ushort planes = BitConverter.ToUInt16(ico, entryOff + 4);
                ushort bpp = BitConverter.ToUInt16(ico, entryOff + 6);
                uint sz = BitConverter.ToUInt32(ico, entryOff + 8);
                uint imgOff = BitConverter.ToUInt32(ico, entryOff + 12);

                byte[] img = new byte[sz];
                Buffer.BlockCopy(ico, (int)imgOff, img, 0, (int)sz);
                ushort iconId = (ushort)(i + 1);
                if (!UpdateResource(h, (IntPtr)3, (IntPtr)iconId, 0, img, sz))
                    throw new Exception("UpdateResource RT_ICON failed");

                bw.Write(w); bw.Write(ht); bw.Write(cc); bw.Write(res);
                bw.Write(planes); bw.Write(bpp); bw.Write(sz); bw.Write(iconId);
            }
            byte[] grpBytes = grp.ToArray();
            if (!UpdateResource(h, (IntPtr)14, (IntPtr)1, 0, grpBytes, (uint)grpBytes.Length))
                throw new Exception("UpdateResource RT_GROUP_ICON failed");
        }
        if (File.Exists(manPath)) {
            byte[] man = File.ReadAllBytes(manPath);
            if (!UpdateResource(h, (IntPtr)24, (IntPtr)1, 0, man, (uint)man.Length))
                throw new Exception("UpdateResource RT_MANIFEST failed");
        }
        if (!EndUpdateResource(h, false)) throw new Exception("EndUpdateResource failed");
    }
}
"@

[IconInjector]::Inject($stagedExe, $icoPath, $manifestPath)
Write-Output "Embedded icon & manifest into staged nothing-os.exe"

# 4. Compress payload.zip
$payloadZip = Join-Path $dist "payload.zip"
if (Test-Path $payloadZip) { Remove-Item -Force $payloadZip }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $payloadZip, [System.IO.Compression.CompressionLevel]::Optimal, $false)
Write-Output "Created payload.zip ($((Get-Item $payloadZip).Length) bytes)"

# 5. Compile single-file NothingDesktopOS-Setup-v<Version>.exe using built-in .NET 4.x csc.exe
$csc = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $csc)) { $csc = "C:\Windows\Microsoft.NET\Framework\v4.0.30319\csc.exe" }
$outSetup = Join-Path $dist "NothingDesktopOS-Setup-v$Version.exe"

& $csc /nologo /target:winexe /optimize+ /platform:anycpu `
    "/out:$outSetup" `
    "/win32icon:$icoPath" `
    "/win32manifest:$setupManifestPath" `
    "/resource:$payloadZip,payload.zip" `
    /reference:System.dll `
    /reference:System.Core.dll `
    /reference:System.Drawing.dll `
    /reference:System.Windows.Forms.dll `
    /reference:System.IO.Compression.dll `
    /reference:System.IO.Compression.FileSystem.dll `
    /reference:Microsoft.CSharp.dll `
    (Join-Path $root "installer\NothingDesktopOSSetup.cs")

if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Cleanup temp staging & zip
Remove-Item -Recurse -Force $stage
Remove-Item -Force $payloadZip

$info = Get-Item $outSetup
Write-Output "BUILT_INSTALLER=$($info.FullName) SIZE_MB=$([math]::Round($info.Length / 1MB, 2))"
