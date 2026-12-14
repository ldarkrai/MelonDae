#Requires -Version 7.0
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$dest = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../assets/brand')).Path
$master = [Drawing.Bitmap]::new(512, 512, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
$graphics = [Drawing.Graphics]::FromImage($master)
$graphics.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
$graphics.ScaleTransform(4, 4)

function Fill-Shape([Drawing.Drawing2D.GraphicsPath]$Path, [string]$Color) {
    $brush = [Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml($Color))
    try { $graphics.FillPath($brush, $Path) } finally { $brush.Dispose(); $Path.Dispose() }
}

function Draw-Melon([int]$Left, [int]$Top, [int]$Width, [int]$Height, [string]$Color) {
    $path = [Drawing.Drawing2D.GraphicsPath]::new()
    $path.AddArc($Left, $Top, $Width, $Height, 12, 156)
    $path.CloseFigure()
    Fill-Shape $path $Color
}

try {
    $background = [Drawing.Drawing2D.GraphicsPath]::new()
    $background.AddArc(4, 4, 48, 48, 180, 90)
    $background.AddArc(76, 4, 48, 48, 270, 90)
    $background.AddArc(76, 76, 48, 48, 0, 90)
    $background.AddArc(4, 76, 48, 48, 90, 90)
    $background.CloseFigure()
    Fill-Shape $background '#16251d'
    Draw-Melon 18 13 92 89 '#75c58a'
    Draw-Melon 25 19 78 78 '#f6d7ae'
    Draw-Melon 28 24 72 70 '#ed687d'

    for ($index=0; $index -lt 3; $index++) {
        $center = @(49,64,79)[$index]
        $height = @(78,87,78)[$index]
        $seed = [Drawing.Drawing2D.GraphicsPath]::new()
        $seed.AddEllipse(-2.6, -4.1, 5.2, 8.2)
        $matrix = [Drawing.Drawing2D.Matrix]::new()
        try {
            $matrix.RotateAt(@(-28,0,28)[$index], [Drawing.PointF]::Empty)
            $matrix.Translate($center, $height, [Drawing.Drawing2D.MatrixOrder]::Append)
            $seed.Transform($matrix)
        } finally { $matrix.Dispose() }
        Fill-Shape $seed '#412831'
    }

    $pen = [Drawing.Pen]::new([Drawing.ColorTranslator]::FromHtml('#f7f4ef'), 6)
    try {
        $pen.StartCap = [Drawing.Drawing2D.LineCap]::Round
        $pen.EndCap = [Drawing.Drawing2D.LineCap]::Round
        $pen.LineJoin = [Drawing.Drawing2D.LineJoin]::Round
        $graphics.DrawLines($pen, [Drawing.Point[]]@(([Drawing.Point]::new(20,44)),([Drawing.Point]::new(20,22)),([Drawing.Point]::new(42,22))))
        $graphics.DrawLines($pen, [Drawing.Point[]]@(([Drawing.Point]::new(110,88)),([Drawing.Point]::new(110,110)),([Drawing.Point]::new(88,110))))
    } finally { $pen.Dispose() }
    $play = [Drawing.Drawing2D.GraphicsPath]::new()
    $play.AddPolygon([Drawing.Point[]]@(([Drawing.Point]::new(55,27)),([Drawing.Point]::new(55,47)),([Drawing.Point]::new(73,37))))
    Fill-Shape $play '#f7f4ef'
} finally { $graphics.Dispose() }

$sizes = @(16, 24, 32, 48, 64, 128, 256)
$images = [Collections.Generic.List[byte[]]]::new()
try {
    foreach ($size in $sizes) {
        $image = [Drawing.Bitmap]::new($size,$size,[Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $canvas = [Drawing.Graphics]::FromImage($image)
        $bytes = [IO.MemoryStream]::new()
        try {
            $canvas.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $canvas.DrawImage($master, 0, 0, $size, $size)
            $image.Save($bytes, [Drawing.Imaging.ImageFormat]::Png)
            $images.Add($bytes.ToArray())
            if ($size -eq 128) { [IO.File]::WriteAllBytes((Join-Path $dest 'melondae.png'), $bytes.ToArray()) }
        } finally { $bytes.Dispose(); $canvas.Dispose(); $image.Dispose() }
    }
} finally { $master.Dispose() }

$icon = [IO.File]::Create((Join-Path $dest 'melondae.ico'))
$writer = [IO.BinaryWriter]::new($icon)
try {
    $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$images.Count)
    $offset = 6 + 16 * $images.Count
    for ($index=0; $index -lt $images.Count; $index++) {
        $side = [byte]($sizes[$index] % 256)
        $writer.Write($side); $writer.Write($side); $writer.Write([byte]0); $writer.Write([byte]0)
        $writer.Write([uint16]1); $writer.Write([uint16]32)
        $writer.Write([uint32]$images[$index].Length); $writer.Write([uint32]$offset)
        $offset += $images[$index].Length
    }
    foreach ($image in $images) { $writer.Write($image) }
} finally { $writer.Dispose() }
