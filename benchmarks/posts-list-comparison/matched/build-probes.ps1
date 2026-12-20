# Use a fresh fixture target. Both projects' dependencies must already be cached.
$ErrorActionPreference = 'Stop'
if (!(Select-String -Path "$PSScriptRoot/larust/Cargo.toml" -SimpleMatch 'sqlx = { version = "0.8"')) {
    throw 'Historical probe only. See README.md for the current SQLx 0.9 benchmarks.'
}
if ((Get-Location).Path -ne $PSScriptRoot) { throw 'Run from the matched directory.' }
if ($env:LIBSQLITE3_FLAGS) { throw 'Run with LIBSQLITE3_FLAGS unset.' }
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$registryPath = (Get-Item "$cargoHome/registry/src/*/laravel-rust-0.2.0").Parent.FullName
if (@($registryPath).Count -ne 1) { throw 'Expected one cached crates.io registry.' }
cargo +1.99.0 build --release --offline --locked --manifest-path larust/Cargo.toml --features read-probe
if ($LASTEXITCODE) { throw 'Stock build failed.' }
$stage = New-Item -ItemType Directory -Path larust/target/engine-test
Copy-Item -LiteralPath larust/target/release/bench-larust.exe -Destination "$stage/stock.exe"
Copy-Item -Recurse -LiteralPath "$registryPath/libsqlite3-sys-0.30.1" -Destination "$stage/sys"
foreach ($file in 'sqlite3.c','sqlite3.h','sqlite3ext.h') {
    Copy-Item -LiteralPath "$registryPath/libsqlite3-sys-0.40.0/sqlite3/$file" -Destination "$stage/sys/sqlite3/$file" -Force
}
Copy-Item -Recurse -LiteralPath larust/src -Destination $stage
Copy-Item -LiteralPath larust/Cargo.lock -Destination $stage
(Get-Content larust/Cargo.toml -Raw).Replace('../../../../crates/', '../../../../../../crates/') | Set-Content "$stage/Cargo.toml"
Add-Content "$stage/Cargo.toml" '[patch.crates-io]'
Add-Content "$stage/Cargo.toml" 'libsqlite3-sys = { path = "sys" }'
cargo +1.99.0 build --release --offline --manifest-path "$stage/Cargo.toml" --features read-probe --target-dir larust/target
if ($LASTEXITCODE) { throw 'Engine build failed.' }
Copy-Item -LiteralPath larust/target/release/bench-larust.exe -Destination "$stage/updated.exe"
try {
    $env:LIBSQLITE3_FLAGS = 'SQLITE_DEFAULT_MEMSTATUS=0'
    cargo +1.99.0 build --release --offline --locked --manifest-path larust/Cargo.toml --features read-probe
    if ($LASTEXITCODE) { throw 'Memory accounting build failed.' }
    Copy-Item -LiteralPath larust/target/release/bench-larust.exe -Destination "$stage/memoff.exe"
    cargo +1.99.0 build --release --offline --locked --manifest-path laravel/Cargo.toml
    if ($LASTEXITCODE) { throw 'Laravel Rust build failed.' }
    Copy-Item -LiteralPath laravel/target/release/bench-laravel.exe -Destination "$stage/laravel-off.exe"
} finally {
    Remove-Item Env:LIBSQLITE3_FLAGS
}
# Restore the unmodified benchmark executables for normal comparisons.
cargo +1.99.0 build --release --offline --locked --manifest-path larust/Cargo.toml
if ($LASTEXITCODE) { throw 'Default build failed.' }
cargo +1.99.0 build --release --offline --locked --manifest-path laravel/Cargo.toml
if ($LASTEXITCODE) { throw 'Default Laravel Rust build failed.' }
