Play local music, stream YouTube and browse album art from your terminal. Choose one command, then run `lilt`. No Rust or Git installation is needed.

**Linux or macOS**

```sh
curl -fsSL https://github.com/sansnow/lilt/releases/latest/download/install.sh | sh
```

**Windows PowerShell**

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/sansnow/lilt/main/install.ps1)))
```

Press **a** to add music, **y** to search YouTube and **?** for shortcuts. Run `lilt --doctor` to check playback.

[Setup guide and manual downloads](https://github.com/sansnow/lilt/blob/main/INSTALL.md) · [Player guide](https://github.com/sansnow/lilt/blob/main/GUIDE.md)

For manual installs, choose the archive for your system. Pick **x64** for Intel or AMD and **arm64** for Apple silicon or Windows and Linux on Arm. The archives need mpv on PATH. The installers handle audio tools for you and verify the package against SHA256SUMS.
