# ezgi

*[English](README.md)*

Terminalde YouTube Music, hareketli şarkı sözleriyle.

![Sahnede şarkı sözleri](resim/sahne.gif)

- **Senin YouTube Music'in.** Ana sayfa kendi sayfan: yeniden dinle, hızlı seçimler, mix'ler, listeler, albümler, sanatçılar, beğeniler ve radyo. Hesap açmadan da çalışır.
- **Önce sözler.** Kelimeler pencereyi bir afiş gibi doldurur: önce içi boştur, söylendikçe dolar; sesi izleyen şeritlerin ya da kapağın bir rengine bürünen sayfanın üstünde durur. Anlamları da görünür: ateş yanar, kar yağar, yanlarına iki renkle bir kalp, bir ay ya da kâğıttan bir uçak çizilir. Satırlar cümlenin ortasından değil, anlamın bittiği yerden bölünür. Kimse söylemezken kapak, sesin ortasında plak gibi döner; arkasında şarkı neyi anlatıyorsa o sürer: yağmur, kor, kalpler, deniz.
- **Gelip gitmenin 38 yolu.** Sayfalar yanar, yağar, daktiloyla yazılır, şifreden çözülür, lazerle kazınır, kara deliğe çekilir ya da sürü hâlinde toplanır: [tarang](https://github.com/vyrx-dev/tarang)'ın bütün efektleri, büyük harfler için baştan yazıldı. Çoğu, onu çağıran söz geçince gelir; onun dışında her şarkı, sesine uyan bir iki efektte kalır.
- **Şarkı gibi hareket eder.** ezgi şarkının temposunu ve karakterini duyar. Sakin şarkıda sayfalar birbirinin içinde erir, kıvrak şarkıda basla salınır, sert şarkıda çarpar.
- **Her şarkı.** Bir şarkının sözlerini kimse zamanlamamışsa ezgi şarkıyı dinler ve hangi satırın ne zaman söylendiğini kendisi bulur. Bunun için şarkının inmesini beklemez. Bu kaydın sözünü kimse yazmamışsa başka yorumcuların sözlerini ve YouTube'un şarkının videolarında duyduklarını dener, yalnızca ses doğrularsa sahneye çıkarır. Yanlış duyulan kelimeler insanların yazdığıyla düzeltilir. Hazır zamanlar da dinlenerek denetlenir; şarkının başka bir kesimine aitse kaydırılır.
- **J-pop, Latin harfleriyle.** Japonca bir şarkıda `r`'ye basınca sözler söylendiği gibi yazılır: 夜に駆ける yerine *yoru ni kakeru*, her kelime kendi zamanında. ezgi bunu kendisi, internetsiz yapar; sözlük yalnızca Japonca şarkılarda açılır.
- **Tek dosya.** mpv, yt-dlp, Python ya da yazı tipi kurmak gerekmez. PipeWire ya da PulseAudio olan her Linux masaüstünde çalışan tek bir programdır.
- **Hafif.** Sayfa dururken neredeyse hiç, sahne tam hareketteyken tek çekirdeğin onda biri kadar.

| Ana sayfa | Plak |
|---|---|
| ![Ana sayfa](resim/ana.png) | ![Kapak plak olarak](resim/plak.png) |

## Kurulum

    curl -fsSL https://raw.githubusercontent.com/shabyous/ezgi/main/install.sh | sh

`~/.local/bin` içine tek dosya koyar, yönetici izni istemez. İstersen [Releases](https://github.com/shabyous/ezgi/releases/latest) sayfasından dosya indir (`x86_64`, ARM için `aarch64`):

| | |
|---|---|
| Her dağıtım, kurulumsuz | `ezgi-x86_64.AppImage`: `chmod +x` yap, aç |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install ./ezgi-x86_64.deb` |
| Fedora | `sudo dnf install --no-gpgchecks ./ezgi-x86_64.rpm` |
| openSUSE | `sudo zypper install --allow-unsigned-rpm ./ezgi-x86_64.rpm` |
| Arch, Omarchy, Manjaro | `sudo pacman -U ezgi-x86_64.pkg.tar.zst` |
| Alpine | `sudo apk add --allow-untrusted ezgi-x86_64.apk` |

Arch, Omarchy ve Manjaro'da (`x86_64`) ezgi sistemle birlikte de güncellenebilir. `/etc/pacman.conf` dosyasının sonuna şunu ekle, sonra `sudo pacman -Syu ezgi` çalıştır:

    [ezgi]
    SigLevel = Optional
    Server = https://github.com/shabyous/ezgi/releases/latest/download

Paketler imzalı değil; pacman onları GitHub'dan aldığı listeyle karşılaştırır.

Kaynaktan, Rust ve bir C derleyicisiyle:

    cargo install --git https://github.com/shabyous/ezgi

En iyi, gerçek renk destekleyen bir terminalde görünür. foot, kitty ve Ghostty en ince noktaları çizer; diğerlerinde noktalar biraz daha büyüktür (`g` ile değişir).

## Kullanım

    ezgi                 aç
    ezgi giris [brave]   tarayıcındaki YouTube Music oturumunu kullan (ya da Kitaplık'ta "Bağlan")
    ezgi cikis           bağlantıyı kaldır
    ezgi dil en|tr       arayüz dilini seç

| Tuş | |
|---|---|
| `1`–`5` | şimdi dinle, ara, çalan, sıradaki, kitaplık |
| `/` | ara |
| `Enter` `Esc` | çal ya da aç, geri |
| `Boşluk` `n` `p` | duraklat, sonraki, önceki |
| `,` `.` | 10 saniye geri ya da ileri |
| `+` `-` | ses |
| `b` `a` | beğen, sıraya ekle |
| `s` | söz sahnesini aç; oradayken afiş ile plak arasında geç |
| `e` | şarkının havası: sesine göre, ya da senin seçtiğin sakin, akıcı, kıvrak veya sert |
| `r` | Japonca sözler Latin harfleriyle ya da yazıldığı gibi; seçim hatırlanır |
| `f` | yalnızca sözler |
| `m` `h` | menüyü, kısayol satırını gizle ya da göster |
| `[` `]` | sözleri 0,1 sn kaydır, şarkı için hatırlanır |
| `g` | ince ya da büyük noktalar |
| `q` | çık |

Fare her yerde çalışır: tıkla, çalmak için çift tıkla, sıraya eklemek için sağ tıkla, çubukları sürükle, afiş/plak şalterinin bir yanına bas. `~/Music` içindeki dosyalar kitaplıkta görünür.

## Bilmen gerekenler

- **Giriş**, her açılışta bu bilgisayardaki bir tarayıcının (Firefox, Chrome, Chromium, Helium, Brave, Edge, Vivaldi, Opera) çerezlerini okur. ezgi bunları diske yazmaz ve yalnızca YouTube'a gönderir.
- **Eşitleme iki yönlüdür**: açılışta, on dakikada bir ve Kitaplık'ı açınca yapılır. Bir tarafta verdiğin ya da geri aldığın beğeni diğerine de geçer; burada çaldıkların YouTube geçmişinde görünür, yani önerilerini de etkiler. Gönderilemeyen, bağlantı gelene kadar bekler. İlk seferde ezgi'deki beğenilerin hesaba eklenir. Tarayıcıdaki hesap değişirse ezgi durur ve yeniden bağlanmanı ister. Çalma listeleri gösterilir ve çalınır, düzenlenmez.
- **Sözler** YouTube Music'ten, [LRCLIB](https://lrclib.net)'den, [lrc.red](https://lrc.red)'den ve YouTube'un otomatik altyazılarından gelir; altyazılar bazen bir kelimeyi yanlış duyar. Dinleyerek bulunan zamanlar iyi bir tahmindir, çoğunlukla yarım saniye içindedir.
- **Romaji** sözlükten gelir. Şarkıcılar bazen bir kelimeyi alışılmıştan farklı okur (運命 için *sadame* gibi); bu, metinden anlaşılamaz.
- ezgi Google'ın ürünü değildir ve belgelenmemiş bir arayüz kullanır; YouTube bir şeyi değiştirirse çalışmayabilir. Yaş sınırı olan şarkılar çalmaz.
- Sakladığı her şey `~/.local/share/ezgi` içindedir.

## Derleme ve test

    cargo test
    cargo test pictures -- --ignored    # bütün sayfaları target/pictures içine çizer
    cargo test effects -- --ignored     # bütün efektleri de

MIT lisansı. Sayfa efektleri [tarang](https://github.com/vyrx-dev/tarang) (MIT) ile onun esinlendiği [TerminalTextEffects](https://github.com/ChrisBuilds/terminaltexteffects)'i izler; kod alınmadı. Yazı tipi Anton (SIL Open Font License, `font/OFL.txt`). Japonca okunuşlar IPADIC sözlüğünden (`sozluk/IPADIC.txt`), paketleyen `sozluk/yap.py`.
