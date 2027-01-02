YouTube Music in the terminal, with lyrics that move. One static program: no mpv, no yt-dlp, no Python. It needs a terminal with true colour and PipeWire or PulseAudio.

**New in 0.4.1**

- J-pop in romaji: press `r` on a Japanese song and its lyrics are written the way they are sung, 夜に駆ける as *yoru ni kakeru*, every word at its own time. Press it again for Japanese. It works offline, and the dictionary is only opened for songs that are Japanese.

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

**0.4.1'de yeni**

- J-pop, Latin harfleriyle: Japonca bir şarkıda `r`'ye basınca sözler söylendiği gibi yazılır, 夜に駆ける yerine *yoru ni kakeru*, her kelime kendi zamanında. Yeniden basınca Japoncaya döner. İnternetsiz çalışır, sözlük yalnızca Japonca şarkılarda açılır.
