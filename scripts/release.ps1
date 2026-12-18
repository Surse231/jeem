# Builds the signed installer and publishes it to the public Surse231/jeem repo.
# Release notes MUST include both Russian and English sections so Jeem displays
# OTA update notes in each user's selected UI language (ru / en / auto-translated).
# Usage:
#   powershell -File scripts\release.ps1 -NotesRu "Что изменилось..." -NotesEn "What changed..."
param(
  [string]$Notes = "",
  [string]$NotesRu = "",
  [string]$NotesEn = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

if (-not [string]::IsNullOrWhiteSpace($NotesRu) -and -not [string]::IsNullOrWhiteSpace($NotesEn)) {
  $Notes = "<!-- lang:ru -->`n$($NotesRu.Trim())`n<!-- /lang:ru -->`n`n---`n`n<!-- lang:en -->`n$($NotesEn.Trim())`n<!-- /lang:en -->"
} elseif (-not [string]::IsNullOrWhiteSpace($NotesRu) -and [string]::IsNullOrWhiteSpace($Notes)) {
  throw "Provide both -NotesRu and -NotesEn so OTA release notes are localized for both Russian and English UI users."
} elseif ($Notes -notmatch '<!--\s*lang:ru\s*-->' -or $Notes -notmatch '<!--\s*lang:en\s*-->') {
  throw "Release notes must be localized! Pass -NotesRu '...' -NotesEn '...' (or include both <!-- lang:ru --> and <!-- lang:en --> blocks in -Notes)."
}

# 1. Verify version consistency across package.json, Cargo.toml, and tauri.conf.json
$pkg = Get-Content "package.json" -Raw | ConvertFrom-Json
$conf = Get-Content "src-tauri\tauri.conf.json" -Raw | ConvertFrom-Json
$cargoToml = Get-Content "src-tauri\Cargo.toml" -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
  throw "Could not parse package version from src-tauri\Cargo.toml"
}
$cargoVersion = $Matches[1]
$version = $conf.version

if ([string]::IsNullOrWhiteSpace($version)) {
  throw "src-tauri\tauri.conf.json version is empty"
}
if ($pkg.version -ne $version -or $cargoVersion -ne $version) {
  throw "Version mismatch detected! package.json=$($pkg.version), Cargo.toml=$cargoVersion, tauri.conf.json=$version"
}

$tag = "v$version"
Write-Host "==> Releasing Jeem $tag (versions verified across package.json, Cargo.toml, tauri.conf.json)"

$keyFile = Join-Path $env:USERPROFILE ".tauri\jeem-updater.key"
$pwdFile = Join-Path $env:USERPROFILE ".tauri\jeem-updater.password"
if (-not (Test-Path -LiteralPath $keyFile)) {
  throw "Updater signing key not found: $keyFile"
}
if (-not (Test-Path -LiteralPath $pwdFile)) {
  throw "Updater signing key password file not found: $pwdFile"
}

$notesFile = Join-Path ([System.IO.Path]::GetTempPath()) ("jeem-release-notes-" + [guid]::NewGuid().ToString("N") + ".md")

try {
  # 2. Run Rust & Node test suites BEFORE loading signing secrets or tagging a release
  Write-Host "==> Running Rust unit tests (cargo test)..."
  cargo test --manifest-path "src-tauri\Cargo.toml"
  if ($LASTEXITCODE -ne 0) {
    throw "cargo test failed with exit code $LASTEXITCODE"
  }

  $nodeTests = @(Get-ChildItem "scripts\*.test.mjs" -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
  if ($nodeTests.Count -gt 0) {
    Write-Host "==> Running Node frontend/contract tests ($($nodeTests.Count) files)..."
    node --test @nodeTests
    if ($LASTEXITCODE -ne 0) {
      throw "node --test failed with exit code $LASTEXITCODE"
    }
  }

  # 3. Load signing & OAuth build environment variables
  $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -LiteralPath $keyFile -Raw).Trim()
  $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content -LiteralPath $pwdFile -Raw).Trim()

  # Google OAuth client (Desktop app) baked into the build; the file lives outside the repo.
  $googleFile = Join-Path $env:USERPROFILE ".tauri\jeem-google-client.json"
  if (Test-Path -LiteralPath $googleFile) {
    $g = Get-Content -LiteralPath $googleFile -Raw | ConvertFrom-Json
    $env:JEEM_GOOGLE_CLIENT_ID = $g.client_id
    $env:JEEM_GOOGLE_CLIENT_SECRET = $g.client_secret
  } else {
    Write-Host "WARNING: $googleFile not found - Google sign-in will NOT be configured in this build"
  }

  # 4. Build signed Tauri release bundle
  Write-Host "==> Building signed Tauri bundle..."
  npm run build
  if ($LASTEXITCODE -ne 0) {
    throw "npm run build failed with exit code $LASTEXITCODE"
  }

  $dir = "src-tauri\target\release\bundle\nsis"
  $exe = Get-ChildItem -LiteralPath $dir -Filter "*_${version}_x64-setup.exe" -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTimeUtc -Descending |
    Select-Object -First 1
  if (-not $exe) {
    throw "Expected NSIS installer '*_${version}_x64-setup.exe' was not found in $dir"
  }
  $sigPath = "$($exe.FullName).sig"
  if (-not (Test-Path -LiteralPath $sigPath)) {
    throw "Expected updater signature file was not found: $sigPath"
  }
  $sig = (Get-Content -LiteralPath $sigPath -Raw).Trim()
  if ([string]::IsNullOrWhiteSpace($sig)) {
    throw "Updater signature file is empty: $sigPath"
  }

  $url = "https://github.com/Surse231/jeem/releases/download/$tag/$($exe.Name)"

  $latest = [ordered]@{
    version   = $version
    notes     = $Notes
    pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms = [ordered]@{
      "windows-x86_64" = [ordered]@{ signature = $sig; url = $url }
    }
  }
  $latestPath = Join-Path $dir "latest.json"
  $json = $latest | ConvertTo-Json -Depth 5
  $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
  [System.IO.File]::WriteAllText((Join-Path $root $latestPath), $json, $utf8NoBom)
  [System.IO.File]::WriteAllText($notesFile, $Notes, $utf8NoBom)

  # 5. Publish GitHub release
  Write-Host "==> Publishing GitHub release $tag..."
  gh release create $tag $exe.FullName $latestPath --repo Surse231/jeem --title "Jeem $tag" --notes-file $notesFile
  if ($LASTEXITCODE -ne 0) {
    throw "gh release create failed with exit code $LASTEXITCODE"
  }
  Write-Host "==> Release $tag published successfully."
} finally {
  Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
  Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
  Remove-Item Env:JEEM_GOOGLE_CLIENT_ID -ErrorAction SilentlyContinue
  Remove-Item Env:JEEM_GOOGLE_CLIENT_SECRET -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $notesFile) {
    Remove-Item -LiteralPath $notesFile -Force -ErrorAction SilentlyContinue
  }
}
