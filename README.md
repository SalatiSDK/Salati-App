# صلاتي · Salati

<p align="center"><img src="assets/brand/logo.png" width="96" alt="Salati"></p>

## العربية

صلاتي تطبيق مواقيت صلاة بسيط ونظيف لكل مسلم، مجاني ومفتوح المصدر. يعرض الصلاة القادمة والعد التنازلي للإقامة، ويشغّل الأذان، بواجهة هادئة بالعربية والإنجليزية. أول إصدار متاح على Windows ويبدأ بالكويت، والمشروع مبني ليتوسع لمنصات أكثر ولدول الخليج وما بعدها.

- التحميل والتعليمات: [salatikw.com](https://salatikw.com)
- الإصدارات: [Releases](https://github.com/SalatiSDK/Salati-App/releases)
- الدعم: support@salatikw.com

### البناء (نسخة Windows)

المتطلبات: Windows 11 x64، وRust (rustup، الإصدار المثبت في `rust-toolchain.toml`)، وVisual Studio C++ Build Tools مع Windows SDK.

```powershell
cargo test --locked
cargo build --release --locked
```

الملف الناتج: `target\release\salati.exe`. لبناء المثبّت ثبّت [Inno Setup 6](https://jrsoftware.org/isinfo.php) ثم شغّل `./packaging/windows/installer/build-installer.ps1` (الناتج في `out\`).

## English

Salati is a clean, simple prayer times app for every Muslim, free and open source. It shows the next prayer and the countdown to the iqama and plays the adhan, with a calm interface in Arabic and English. The first release is available for Windows, starting with Kuwait, and the project is built to grow to more platforms and countries across the Gulf and beyond.

- Download and help: [salatikw.com](https://salatikw.com)
- Releases: [Releases](https://github.com/SalatiSDK/Salati-App/releases)
- Support: support@salatikw.com

### Build (Windows version)

Requirements: Windows 11 x64, Rust (rustup; the version pinned in `rust-toolchain.toml`), and Visual Studio C++ Build Tools with the Windows SDK.

```powershell
cargo test --locked
cargo build --release --locked
```

Output: `target\release\salati.exe`. To build the installer, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run `./packaging/windows/installer/build-installer.ps1` (output in `out\`).

## Privacy

See [PRIVACY.md](PRIVACY.md).

## License

Salati is licensed under the GNU General Public License v3.0 only ([LICENSE](LICENSE)). It is built with [Slint](https://slint.dev), used under its GPLv3 option. Third-party notices are in [third-party/](third-party/). The adhan recordings in `assets/adhan` are included with permission from their sources and are not covered by the GPL; see [third-party/README.md](third-party/README.md).
