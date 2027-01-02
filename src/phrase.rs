//! Where a line may be parted. "Gözlerinin | rengi" and "in the | dark" are torn, "ağladım, |
//! ama" is a breath: pages and rows of the stage are cut by this and not by length alone.

/// Breaks that cost less than a page of their own, and those that cost more.
pub const GOOD: f64 = 0.0;
pub const PLAIN: f64 = 1.5;
pub const CLOSE: f64 = 4.0;
pub const TORN: f64 = 12.0;

/// Lean on the word after them, and hang on the one before them.
struct Tongue {
    forward: &'static str,
    softly: &'static str,
    back: &'static str,
    back_softly: &'static str,
    /// Start a new thought.
    joins: &'static str,
}

const TURKISH: Tongue = Tongue {
    forward: "bir bu şu o her hiçbir herhangi hangi en çok daha pek ne kaç benim senin onun bizim sizin onların ve ile veya ya hem eğer sanki ama fakat çünkü iki üç bin yüz tek",
    softly: "hiç nasıl neden niye bütün tüm böyle öyle şöyle artık hep yine sen ben biz siz bana sana ona seni beni onu bizi sizi",
    back: "mi mı mu mü de da ki ile için gibi kadar diye bile ise göre beri rağmen dolayı değil değilim değilsin değiliz değildi",
    back_softly: "var yok vardı yoktu sonra önce üzere olur oldu oldum olsun olsa olmaz olmadı olmuş olacak olan et etme etti ettim ettin eder eden ederim etmem etmez",
    joins: "ve ama fakat çünkü eğer yoksa ancak sanki belki lakin oysa hem",
};

const OTHERS: Tongue = Tongue {
    forward: "a an the my your his her its our their in on at to of for from with by into onto over under through without about like as than every each and but or so because if when while 'cause cause till until am are is was were be been gonna wanna gotta can could will would should must may might do does did don't doesn't didn't can't couldn't won't wouldn't shouldn't ain't isn't wasn't aren't never not no i'm you're we're they're he's she's it's that's there's i'll you'll we'll he'll she'll they'll it'll i've you've we've they've i'd you'd we'd he'd she'd \
        el la los las un una en por con sin mi tu su que y de del al le les des du et je il elle ma ta sa der das ein eine mein meine dein deine ich und o os as um uma do da dos das em no na não com meu minha",
    softly: "i you he she it we they this that these those too very just all some any one two what who how why where more let let's make take give",
    back: "n't",
    back_softly: "me him them us it up down out off away back again",
    joins: "and but or because if when while 'cause cause till until where so then que y pero porque et mais und aber e mas",
};

fn is(word: &str, of: &str) -> bool {
    !word.is_empty() && of.split_whitespace().any(|w| w == word)
}

/// "mısın", "miydi", "muyum": the question always follows its word.
fn asks(w: &str) -> bool {
    ["mı", "mi", "mu", "mü"].iter().any(|m| w.strip_prefix(m).is_some_and(|rest| ["", "s", "sın", "sin", "sun", "sün", "yım", "yim", "yum", "yüm", "yız", "yiz", "yuz", "yüz", "sınız", "siniz", "sunuz", "sünüz", "ydı", "ydi", "ydu", "ydü", "ymış", "ymiş", "ymuş", "ymüş", "dır", "dir", "dur", "dür"].contains(&rest)))
}

/// Turkish puts the verb last: what is before it belongs to it, and after it a thought is over.
fn acts(w: &str) -> bool {
    let n = w.chars().count();
    let any = |ends: &str| ends.split(' ').any(|e| w.ends_with(e));
    !is(w, "şimdi kendi hadi haydi") && (any("yor yorum yorsun yoruz yorlar acak ecek acağım eceğim acaksın eceksin mış miş muş müş") || n > 4 && any("dı di du dü tı ti tu tü maz mez mam mem") || n > 5 && any("dım dim dum düm tım tim tum tüm dın din dun dün tın tin tun tün dık dik duk dük tık tik tuk tük"))
}

/// What a break between these two words costs, from `GOOD` to `TORN`.
pub fn tie(a: &str, b: &str, turkish: bool) -> f64 {
    if a.trim_end_matches(['"', '\'', '”', '’', ')', ']']).ends_with(['.', ',', ';', ':', '!', '?', '…', '—']) || b.starts_with(['(', '[']) {
        return GOOD;
    }
    // İ and I are the letters they look like only in Turkish.
    let bare = |w: &str| {
        let w = w.replace(['’', '‘', '`'], "'");
        let w = if turkish { w.replace('İ', "i").replace('I', "ı") } else { w };
        w.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_string()
    };
    let (a, b) = (bare(a), bare(b));
    let t = if turkish { &TURKISH } else { &OTHERS };
    // "Kalbimin sahibi": whose, and then what.
    let whose = turkish && a.chars().count() > 5 && ["nın", "nin", "nun", "nün", "mın", "min", "mun", "mün"].iter().any(|e| a.ends_with(e));
    if is(&b, t.back) || turkish && asks(&b) || is(&a, t.forward) {
        TORN
    } else if is(&b, t.joins) {
        GOOD
    } else if whose || is(&a, t.softly) || is(&b, t.back_softly) || a == b {
        CLOSE
    } else if turkish && acts(&a) {
        PLAIN - 1.0
    } else if turkish && acts(&b) {
        PLAIN + 1.0
    } else {
        PLAIN
    }
}

/// The same for Japanese in Latin letters: a particle closes what is before it.
pub fn tie_romaji(a: &str, b: &str) -> f64 {
    if a.ends_with([',', '.', '!', '?', '…', '”', ')', ']']) || b.starts_with(['(', '[', '“']) {
        return GOOD;
    }
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    let (a, b) = (bare(a), bare(b));
    const AFTER: &str = "wa ga wo ni de to no mo e ka ne yo sa na ya zo ze kara made yori dake sae shika nado bakari kurai gurai demo tte nante datte kedo keredo noni node shi da datta desu deshita darou deshou janai nara you rashii mitai iru ita inai iku kuru kita shimau hoshii";
    if is(&b, AFTER) || is(&a, "kono sono ano dono konna sonna anna donna") {
        TORN
    } else if is(&a, "no na") || a == b {
        CLOSE
    } else if is(&a, AFTER) {
        PLAIN - 1.0
    } else {
        PLAIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_particle_closes_what_is_before_it() {
        for (a, b) in [("yoru", "ni"), ("sono", "te"), ("tokete", "iku")] {
            assert_eq!(tie_romaji(a, b), TORN, "{a} {b}");
        }
        assert!(tie_romaji("yoru", "kakeru") == PLAIN && tie_romaji("ni", "kakeru") < PLAIN && tie_romaji("kimi,", "no") == GOOD);
    }

    #[test]
    fn words_that_belong_together_stay_together() {
        for (a, b) in [("bir", "gün"), ("senin", "için"), ("sevdin", "mi"), ("Gelir", "misin"), ("ben", "de"), ("rüya", "gibi"), ("her", "gece"), ("Bu", "aşk")] {
            assert_eq!(tie(a, b, true), TORN, "{a} {b}");
        }
        for (a, b) in [("in", "the"), ("the", "dark"), ("I'm", "falling"), ("don’t", "go"), ("my", "heart")] {
            assert_eq!(tie(a, b, false), TORN, "{a} {b}");
        }
        for (a, b, t) in [("gözlerinin", "rengi", true), ("yardım", "et", true), ("I", "love", false), ("give", "up", false), ("uyan", "uyan", true)] {
            assert_eq!(tie(a, b, t), CLOSE, "{a} {b}");
        }
    }

    #[test]
    fn a_breath_is_a_good_place() {
        for (a, b, t) in [("gittin,", "bir", true), ("ağladım", "ama", true), ("the,", "dark", false), ("falling", "and", false), ("moonlight", "(you're", false)] {
            assert_eq!(tie(a, b, t), GOOD, "{a} {b}");
        }
        // Look like a question or a small word, but are none.
        for (a, b) in [("gecenin", "mutlu"), ("yolunu", "gözlüyor"), ("zaman", "misafir")] {
            assert!(tie(a, b, true) < TORN, "{a} {b}");
        }
        assert_eq!(tie("yolunu", "akşamları", true), PLAIN);
        assert!(tie("yolunu", "gözlüyor", true) > PLAIN && tie("gözlüyor", "akşamları", true) < PLAIN);
    }
}
