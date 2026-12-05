# Renders the Hop app icon (1024x1024 PNG) with GDI+.
# The mark: a ring (where the AirPods are), an arc (the hop), a dot (where they land).
#   powershell -ExecutionPolicy Bypass -File tools/make-icon.ps1
param(
    [string]$Out = (Join-Path $PSScriptRoot "..\ios\Hop\Hop\Assets.xcassets\AppIcon.appiconset\AppIcon-1024.png")
)

Add-Type -AssemblyName System.Drawing

$size = 1024
$scale = 2                      # supersample, then downscale for clean edges
$s = $size * $scale
$bmp = New-Object System.Drawing.Bitmap $s, $s
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality

function C([int]$r, [int]$gr, [int]$b, [int]$a = 255) { [System.Drawing.Color]::FromArgb($a, $r, $gr, $b) }

# Background: near-white to soft grey, the AirPods-box palette.
$rect = New-Object System.Drawing.Rectangle 0, 0, $s, $s
$bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, (C 255 255 255), (C 226 228 234), 90
$g.FillRectangle($bg, $rect)

# Geometry (in 1024 space, scaled below). cy is chosen so the mark's
# bounding box (arc top to dot bottom) is optically centred.
$cx = 512; $cy = 690; $r = 300
$start = 202; $sweep = 136
$stroke = 56
$ringR = 56; $ringStroke = 28
$dotR = 88
$gap = 26                       # clear space between the arc and each end

$blueTop = C 10 132 255
$blueBottom = C 0 92 230
$arcRect = New-Object System.Drawing.RectangleF (($cx - $r) * $scale), (($cy - $r) * $scale), (2 * $r * $scale), (2 * $r * $scale)
$pen = New-Object System.Drawing.Pen $blueTop, ($stroke * $scale)
$pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
$pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round

function EndPoint([double]$deg) {
    $rad = $deg * [Math]::PI / 180
    New-Object System.Drawing.PointF (($cx + $r * [Math]::Cos($rad)) * $scale), (($cy + $r * [Math]::Sin($rad)) * $scale)
}
$from = EndPoint $start
$to = EndPoint ($start + $sweep)

# Soft contact shadow under the landing dot.
$shadowR = 96 * $scale
$shadow = New-Object System.Drawing.Drawing2D.GraphicsPath
$shadow.AddEllipse(($to.X - $shadowR), ($to.Y - $shadowR * 0.35 + 66 * $scale), (2 * $shadowR), ($shadowR * 0.7))
$shadowBrush = New-Object System.Drawing.Drawing2D.PathGradientBrush $shadow
$shadowBrush.CenterColor = C 0 40 120 46
$shadowBrush.SurroundColors = @((C 0 40 120 0))
$g.FillPath($shadowBrush, $shadow)

# The arc stops short of the ring and the dot, leaving an even gap. The
# trim is the angle subtended by (end radius + gap + round cap).
$degPerPx = 180 / ([Math]::PI * $r)
$trimStart = ($ringR + $ringStroke / 2 + $gap + $stroke / 2) * $degPerPx
$trimEnd = ($dotR + $gap + $stroke / 2) * $degPerPx
# GDI+'s DrawArc is a Bézier approximation whose ends kink under round
# caps, so the arc is sampled as a dense polyline instead.
$pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
$arcFrom = $start + $trimStart
$arcSweep = $sweep - $trimStart - $trimEnd
$steps = 240
$points = for ($i = 0; $i -le $steps; $i++) { EndPoint ($arcFrom + $arcSweep * $i / $steps) }
$g.DrawLines($pen, [System.Drawing.PointF[]]$points)

# Origin ring.
$rr = $ringR * $scale
$ringPen = New-Object System.Drawing.Pen $blueTop, ($ringStroke * $scale)
$g.DrawEllipse($ringPen, ($from.X - $rr), ($from.Y - $rr), (2 * $rr), (2 * $rr))

# Landing dot. The brush rect is padded so the gradient never wraps.
$dr = $dotR * $scale
$dotRect = New-Object System.Drawing.RectangleF ($to.X - $dr), ($to.Y - $dr), (2 * $dr), (2 * $dr)
$brushRect = New-Object System.Drawing.RectangleF ($dotRect.X - 2), ($dotRect.Y - 2), ($dotRect.Width + 4), ($dotRect.Height + 4)
$dotBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush $brushRect, $blueTop, $blueBottom, 90
$g.FillEllipse($dotBrush, $dotRect)

# Downscale.
$final = New-Object System.Drawing.Bitmap $size, $size
$fg = [System.Drawing.Graphics]::FromImage($final)
$fg.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$fg.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$fg.DrawImage($bmp, 0, 0, $size, $size)

$dir = Split-Path $Out -Parent
New-Item -ItemType Directory -Force $dir | Out-Null
$final.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $fg.Dispose(); $bmp.Dispose(); $final.Dispose()
Write-Output "Wrote $Out"
