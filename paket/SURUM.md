YouTube Music in the terminal, with lyrics that move. One static program: no mpv, no yt-dlp, no Python. It needs a terminal with true colour and PipeWire or PulseAudio.

**New in 0.4.0**

- 38 new ways for a page of lyrics to come and go, after [tarang](https://github.com/vyrx-dev/tarang). Most wait for their word: "burn" burns, "fall" falls, a secret is decrypted. Apart from those a song keeps to the one or two that suit its sound.
- Lines are parted where a thought ends, no longer in the middle of a phrase.
- Behind the record goes on what the song is about: hearts, embers, rain, the sea.
- Lyrics come from [lrc.red](https://lrc.red) too.
- Words are taken as they are meant: "don't cry" no longer brings rain.
- If YouTube takes your connection for a bot, as it does with many VPNs, ezgi now says so.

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

**0.4.0'da yeni**

- Söz sayfaları için [tarang](https://github.com/vyrx-dev/tarang)'dan esinlenen 38 yeni geliş ve gidiş. Çoğu kendi sözünü bekler: "yandım" yanar, "düştüm" düşer, sır şifreden çözülür. Onun dışında her şarkı, sesine uyan bir iki efektte kalır.
- Satırlar cümlenin ortasından değil, anlamın bittiği yerden bölünür.
- Plağın arkasında şarkı neyi anlatıyorsa o sürer: kalpler, kor, yağmur, deniz.
- Sözler artık [lrc.red](https://lrc.red)'den de gelir.
- Kelimeler söylendiği anlamda alınır: "ağlama" artık yağmur getirmez.
- YouTube bağlantını bot sanırsa (VPN'lerde sık olur) ezgi bunu açıkça söyler.
