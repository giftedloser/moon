# What scripts\package.ps1 builds for Moon's installer.
@{
    name     = "Moon"
    manifest = "apps\moon\app\Cargo.toml"
    crates   = @("-p", "moon")
    exe      = "moon-app.exe"
}
