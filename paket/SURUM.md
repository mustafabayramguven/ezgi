YouTube Music in the terminal, with lyrics that move. One static program: no mpv, no yt-dlp, no Python. It needs a terminal with true colour and PipeWire or PulseAudio.

**New in 0.3.2:** on Arch, ezgi can update together with the system: the [README](https://github.com/shabyous/ezgi#install) has the lines for `pacman.conf`. `ezgi login` also finds the session of the Helium browser, and music files named like "01. Artist - Title" no longer have the track number in the artist's name.

**Any distribution**

    curl -fsSL https://raw.githubusercontent.com/shabyous/ezgi/main/install.sh | sh

**Or one of the files below** (`x86_64` for most computers, `aarch64` for ARM)

| | |
|---|---|
| Any, no installation | `ezgi-x86_64.AppImage`: `chmod +x`, then open it |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install ./ezgi-x86_64.deb` |
| Fedora | `sudo dnf install --no-gpgchecks ./ezgi-x86_64.rpm` |
| openSUSE | `sudo zypper install --allow-unsigned-rpm ./ezgi-x86_64.rpm` |
| Arch, Omarchy, Manjaro | `sudo pacman -U ezgi-x86_64.pkg.tar.zst` |
| Alpine | `sudo apk add --allow-untrusted ezgi-x86_64.apk` |
| Anything else | `ezgi-x86_64.tar.gz` has the program itself |

Then run `ezgi`. It works without an account; `ezgi login` uses the YouTube Music session of your browser.

---

Terminalde YouTube Music, hareketli şarkı sözleriyle. Yukarıdaki tek satırlık komut her dağıtımda kurar; istersen dağıtımının paketini indir ya da AppImage'ı çalıştırılabilir yapıp aç. Arayüz sistem dilini izler, `ezgi dil tr` Türkçeye çevirir.

**0.3.2'de yeni:** Arch'ta ezgi sistemle birlikte güncellenebiliyor; `pacman.conf` satırları [README](https://github.com/shabyous/ezgi/blob/main/README.tr.md#kurulum)'de. `ezgi login` artık Helium tarayıcısındaki oturumu da buluyor; "01. Sanatçı - Şarkı" gibi adlandırılmış müzik dosyalarında parça numarası sanatçı adına karışmıyor.
