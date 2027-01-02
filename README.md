# ezgi

*[Türkçe](README.tr.md)*

YouTube Music in the terminal, with lyrics that move.

![Lyrics on the stage](resim/sahne.gif)

- **Your YouTube Music.** The home page is your own: listen again, quick picks, mixes, playlists, albums, artists, likes and radio. It works without an account too.
- **Lyrics as the main thing.** Words fill the window like a poster: hollow at first, filled as they are sung, on strips that follow the voice or on a page that turns one colour of the cover. What they mean shows: fire burns, snow falls, and a heart, a moon or a paper plane is drawn beside them in two colours. Lines are parted where a thought ends, not in the middle of a phrase. While nobody sings, the cover spins as a record inside the sound, and behind it goes on what the song is about: rain, embers, hearts, the sea.
- **38 ways to come and go.** Pages burn, rain down, are typed, decrypted, etched by a laser, sucked into a black hole or put together by a swarm: every effect of [tarang](https://github.com/vyrx-dev/tarang), written anew for big letters. Most wait for the words that call for them; apart from those a song keeps to the one or two that suit its sound.
- **Moves like the song.** ezgi hears the tempo and the character of a song. In a calm one the pages melt into each other, in a lively one they swing with the bass, in a hard one they slam.
- **Every song.** If nobody has timed the lyrics of a song, ezgi listens to it and works out when each line is sung. This starts while the song is still arriving. If nobody wrote the words down for this recording, it tries those of other singers and the ones YouTube heard in videos of the song, and puts them on the stage only if the sound agrees. Misheard words are corrected with what people wrote. Published times are checked by ear too: if they belong to another cut of the song, they are moved.
- **J-pop in romaji.** Press `r` on a Japanese song and its lyrics are written the way they are sung: 夜に駆ける becomes *yoru ni kakeru*, every word at its own time. ezgi does this itself and offline; the dictionary is only opened for songs that are Japanese.
- **One file.** No mpv, no yt-dlp, no Python, no fonts to install. It is one static program for any Linux desktop with PipeWire or PulseAudio.
- **Light.** Next to nothing while a page stands still, about a tenth of one core with the stage in full motion.

| Home | The record |
|---|---|
| ![Home page](resim/ana.png) | ![The cover as a record](resim/plak.png) |

## Install

    curl -fsSL https://raw.githubusercontent.com/shabyous/ezgi/main/install.sh | sh

This puts one file into `~/.local/bin` and needs no root. Or take a file from [Releases](https://github.com/shabyous/ezgi/releases/latest) (`x86_64`, or `aarch64` for ARM):

| | |
|---|---|
| Any distribution, no installation | `ezgi-x86_64.AppImage`: `chmod +x`, then open it |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install ./ezgi-x86_64.deb` |
| Fedora | `sudo dnf install --no-gpgchecks ./ezgi-x86_64.rpm` |
| openSUSE | `sudo zypper install --allow-unsigned-rpm ./ezgi-x86_64.rpm` |
| Arch, Omarchy, Manjaro | `sudo pacman -U ezgi-x86_64.pkg.tar.zst` |
| Alpine | `sudo apk add --allow-untrusted ezgi-x86_64.apk` |

On Arch, Omarchy and Manjaro (`x86_64`), ezgi can also update together with the system. Add this to the end of `/etc/pacman.conf`, then run `sudo pacman -Syu ezgi`:

    [ezgi]
    SigLevel = Optional
    Server = https://github.com/shabyous/ezgi/releases/latest/download

The packages are not signed; pacman checks them against the list it gets from GitHub.

From source, with Rust and a C compiler:

    cargo install --git https://github.com/shabyous/ezgi

It looks best in a terminal with true colour. foot, kitty and Ghostty draw the finest dots; others get slightly larger ones (`g` switches).

## Use

    ezgi                 open
    ezgi login [brave]   use the YouTube Music session of your browser (or: library, "Connect")
    ezgi logout          forget it
    ezgi lang en|tr      language of the interface

| Key | |
|---|---|
| `1`–`5` | listen now, search, playing, queue, library |
| `/` | search |
| `Enter` `Esc` | play or open, back |
| `Space` `n` `p` | pause, next, previous |
| `,` `.` | 10 seconds back or forward |
| `+` `-` | volume |
| `b` `a` | like, add to queue |
| `s` | open the lyric stage; there, switch between the poster and the record |
| `e` | how this song moves: by its sound, or calm, flowing, dancing or hard as you choose |
| `r` | Japanese lyrics in romaji, or as they are written; remembered |
| `f` | nothing but the lyrics |
| `m` `h` | hide or show the menu, the line of keys |
| `[` `]` | shift the lyrics by 0.1 s, remembered for the song |
| `g` | finer or larger dots |
| `q` | quit |

The mouse works everywhere: click, double click to play, right click to queue, drag the bars, press a side of the poster/record switch. Music files in `~/Music` are listed in the library.

## Good to know

- **Signing in** reads the cookies of a browser on this computer (Firefox, Chrome, Chromium, Helium, Brave, Edge, Vivaldi, Opera) each time ezgi starts. They are not written to disk by ezgi and go only to YouTube.
- **Sync goes both ways**, at the start, every ten minutes and when you open the library. Likes given or taken back on either side reach the other, and songs played here appear in YouTube's history, so they count for its recommendations. What cannot be sent waits until there is a connection. The first time, likes you already have in ezgi are added to the account. If the browser changes to another account, ezgi stops and asks you to connect again. Playlists are shown and played, not edited.
- **Lyrics** come from YouTube Music, [LRCLIB](https://lrclib.net), [lrc.red](https://lrc.red) and YouTube's automatic captions, which may mishear a word. Times worked out by listening are a good guess, usually within half a second.
- **Romaji** comes from a dictionary. Singers sometimes give a word another reading than usual (運命 as *sadame*); that cannot be known from the text.
- ezgi is not made or approved by Google and uses an interface that is not documented, so it can stop working when YouTube changes something. Songs with an age limit do not play.
- Everything it keeps is in `~/.local/share/ezgi`.

## Build and test

    cargo test
    cargo test pictures -- --ignored    # draws every page into target/pictures
    cargo test effects -- --ignored     # and every effect

MIT licence. The page effects follow [tarang](https://github.com/vyrx-dev/tarang) (MIT) and [TerminalTextEffects](https://github.com/ChrisBuilds/terminaltexteffects), which inspired it; no code was taken over. The typeface is Anton (SIL Open Font License, `font/OFL.txt`). The Japanese readings are those of IPADIC (`sozluk/IPADIC.txt`), packed by `sozluk/yap.py`.
