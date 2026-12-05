# Builds desktop/res/hop.ico from the app icon art: the 1024px PNG drawn
# into a rounded square at each Windows icon size, packed as PNG entries.
#   powershell -ExecutionPolicy Bypass -File tools/make-ico.ps1
param(
    [string]$Source = (Join-Path $PSScriptRoot "..\ios\Hop\Hop\Assets.xcassets\AppIcon.appiconset\AppIcon-1024.png"),
    [string]$Destination = (Join-Path $PSScriptRoot "..\desktop\res\hop.ico")
)

Add-Type -AssemblyName System.Drawing
$art = [System.Drawing.Image]::FromFile((Resolve-Path $Source))
$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)

function Render-Png([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # A small inset keeps the tile off the cell edges, like Windows' own icons.
    $inset = [Math]::Max(1, [Math]::Round($size * 0.04))
    $side = $size - 2 * $inset
    $d = 2 * ($side * 0.225)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($inset, $inset, $d, $d, 180, 90)
    $path.AddArc($inset + $side - $d, $inset, $d, $d, 270, 90)
    $path.AddArc($inset + $side - $d, $inset + $side - $d, $d, $d, 0, 90)
    $path.AddArc($inset, $inset + $side - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    $g.SetClip($path)
    $g.DrawImage($art, $inset, $inset, $side, $side)
    $g.ResetClip()
    # Hairline edge so the light tile reads on light backgrounds.
    $edge = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb(40, 0, 0, 0)), ([Math]::Max(1, $size / 128))
    $g.DrawPath($edge, $path)
    $g.Dispose()

    $file = Join-Path $env:TEMP "hop-ico-$size.png"
    $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    return $file
}

$files = @()
foreach ($s in $sizes) { $files += Render-Png $s }
$art.Dispose()

# ICONDIR, then one ICONDIRENTRY per image, then the PNG payloads.
$stream = New-Object System.IO.MemoryStream
$writer = New-Object System.IO.BinaryWriter -ArgumentList $stream
$writer.Write([UInt16]0)
$writer.Write([UInt16]1)
$writer.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $length = (Get-Item $files[$i]).Length
    $dim = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $writer.Write([byte]$dim)
    $writer.Write([byte]$dim)
    $writer.Write([byte]0)
    $writer.Write([byte]0)
    $writer.Write([UInt16]1)
    $writer.Write([UInt16]32)
    $writer.Write([UInt32]$length)
    $writer.Write([UInt32]$offset)
    $offset += $length
}
foreach ($file in $files) {
    $bytes = [System.IO.File]::ReadAllBytes($file)
    $writer.Write($bytes, 0, $bytes.Length)
    Remove-Item $file
}
$writer.Flush()

New-Item -ItemType Directory -Force (Split-Path $Destination -Parent) | Out-Null
[System.IO.File]::WriteAllBytes($Destination, $stream.ToArray())
Write-Output "Wrote $Destination ($($stream.Length) bytes, sizes: $($sizes -join ', '))"
