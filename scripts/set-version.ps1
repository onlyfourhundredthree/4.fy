# Sets the version of a release in Cargo.toml and Cargo.lock, for the build of the Release
# workflow only: it is never committed. Run it from the root of a checkout.
#
#   BASE     the version in Cargo.toml
#   VERSION  the version to build, as scripts/release-plan.sh worked it out

function Get-Crates($version) {
  (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages |
    Where-Object version -eq $version | ForEach-Object name
}
$old = [regex]::Escape($env:BASE)
$before = @(Get-Crates $env:BASE)
$toml = [IO.File]::ReadAllText("$PWD/Cargo.toml")
$toml = ([regex]"(?m)^version = `"$old`"").Replace($toml, "version = `"$env:VERSION`"", 1)
[IO.File]::WriteAllText("$PWD/Cargo.toml", $toml)
# The crates that take the workspace version have it in Cargo.lock too.
$crates = @(Get-Crates $env:VERSION | Where-Object { $_ -in $before })
if ($crates.Count -eq 0) { Write-Error "No crate takes the version from Cargo.toml"; exit 1 }
$lock = [IO.File]::ReadAllText("$PWD/Cargo.lock")
foreach ($crate in $crates) {
  $lock = $lock -replace "(name = `"$([regex]::Escape($crate))`"\r?\nversion = )`"$old`"", "`${1}`"$env:VERSION`""
}
[IO.File]::WriteAllText("$PWD/Cargo.lock", $lock)
"Version $env:VERSION for: $($crates -join ', ')"
