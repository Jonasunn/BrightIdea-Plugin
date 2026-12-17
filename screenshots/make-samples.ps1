# Makes the made-up sample files shown in the product page's screenshots: a "Sýnisefni" folder
# with a few sub-folders and four simple signage pictures (gradients with a short text).
# Nothing here comes from a real BrightSign account, screen or network.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$root = Join-Path $PSScriptRoot "sample-files\Sýnisefni"
foreach ($d in @("Myndbönd", "Sumar", "Vetur", "Viðburðir")) {
  New-Item -ItemType Directory -Force (Join-Path $root $d) | Out-Null
}

function Make-Picture($name, $text, $c1, $c2) {
  $w = 1920; $h = 1080
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = "AntiAlias"
  $g.TextRenderingHint = "AntiAliasGridFit"
  $rect = New-Object System.Drawing.Rectangle 0, 0, $w, $h
  $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, ([System.Drawing.ColorTranslator]::FromHtml($c1)), ([System.Drawing.ColorTranslator]::FromHtml($c2)), 35
  $g.FillRectangle($brush, $rect)
  $circle = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(40, 255, 255, 255))
  $g.FillEllipse($circle, 1180, -220, 1000, 1000)
  $g.FillEllipse($circle, -300, 620, 760, 760)
  $font = New-Object System.Drawing.Font "Segoe UI Semibold", 120
  $small = New-Object System.Drawing.Font "Segoe UI", 44
  $white = [System.Drawing.Brushes]::White
  $g.DrawString($text, $font, $white, 140, 380)
  $g.DrawString("Sýnishorn", $small, (New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(200, 255, 255, 255))), 150, 600)
  $bmp.Save((Join-Path $root $name), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}

Make-Picture "Hádegisréttir.png" "Réttir dagsins" "#3B6E4F" "#C9A64B"
Make-Picture "Kaffi vikunnar.png" "Kaffi vikunnar" "#5B3A29" "#D08B4C"
Make-Picture "Opið alla daga.png" "Opið alla daga" "#1F3C73" "#3FA7C9"
Make-Picture "Velkomin.png" "Velkomin" "#7A2E3B" "#E0734F"
Write-Host "Sample files: $root"
