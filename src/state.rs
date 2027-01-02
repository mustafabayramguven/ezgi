//! What is kept between runs.
use crate::feel::Kind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Track {
    /// YouTube video id, or an absolute path for a file on this computer.
    pub id: String,
    pub title: String,
    pub artist: String,
    /// First credited artist.
    pub lead: String,
    pub album: String,
    pub secs: u32,
    pub art: String,
}

impl Track {
    pub fn local(&self) -> bool {
        self.id.starts_with('/')
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Play {
    pub id: String,
    pub at: u64,
    /// Came from YouTube Music; its time is a guess that only keeps the order.
    #[serde(default)]
    pub yt: bool,
    /// Not in the account's history yet.
    #[serde(default)]
    pub owed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub tracks: HashMap<String, Track>,
    pub plays: Vec<Play>,
    /// Newest first.
    pub liked: Vec<String>,
    /// Likes seen on the YouTube account at the last sync.
    pub remote_likes: HashSet<String>,
    /// yt-dlp browser spec whose YouTube session is used, once logged in.
    pub browser: Option<String>,
    /// Name of the account that all this is shared with.
    pub account: Option<String>,
    pub volume: i64,
    /// Language of the interface; None: that of the computer.
    pub lang: Option<String>,
    /// The record instead of the lyrics.
    pub record: bool,
    /// Japanese lyrics in Latin letters.
    pub romaji: bool,
    pub hide_menu: bool,
    pub hide_keys: bool,
    /// Coarse or fine picture; None: whatever this terminal can draw.
    pub coarse: Option<bool>,
    /// Seconds the lyrics of a song were moved by hand.
    pub offsets: HashMap<String, f64>,
    /// How a song moves, where that was chosen by hand.
    pub feels: HashMap<String, Kind>,
}

impl Default for State {
    fn default() -> Self {
        State { tracks: HashMap::new(), plays: vec![], liked: vec![], remote_likes: HashSet::new(), browser: None, account: None, volume: 80, lang: None, record: false, romaji: false, hide_menu: false, hide_keys: false, coarse: None, offsets: HashMap::new(), feels: HashMap::new() }
    }
}

impl State {
    pub fn add(&mut self, tracks: &[Track]) -> Vec<String> {
        for t in tracks {
            let old = self.tracks.entry(t.id.clone()).or_insert_with(|| t.clone());
            // Shelves often omit the length or album that a radio or search result has.
            if old.secs == 0 {
                old.secs = t.secs;
            }
            if old.album.is_empty() {
                old.album = t.album.clone();
            }
        }
        tracks.iter().map(|t| t.id.clone()).collect()
    }

    pub fn get(&self, ids: &[String]) -> Vec<Track> {
        ids.iter().filter_map(|i| self.tracks.get(i).cloned()).collect()
    }

    /// Newest first, each song once.
    pub fn history(&self) -> Vec<Track> {
        let mut seen = HashSet::new();
        self.plays.iter().rev().filter(|p| seen.insert(&p.id)).filter_map(|p| self.tracks.get(&p.id).cloned()).collect()
    }

    /// Both sides' likes as one: what was added or taken away on either since the last time.
    /// `sure`: songs whose like is known better than from the list, which lags behind.
    pub fn merge_likes(&mut self, remote: &[Track], sure: &[(String, bool)]) {
        let mut now = self.add(remote);
        // The account may list a song twice.
        let mut seen = HashSet::new();
        now.retain(|i| seen.insert(i.clone()));
        for (id, on) in sure {
            now.retain(|i| *on || i != id);
        }
        let known = |id: &String| now.contains(id) || sure.contains(&(id.clone(), true));
        // Taken away here, and the account has yet to hear of it.
        let mut out: Vec<String> = now.iter().filter(|i| self.liked.contains(i) || !self.remote_likes.contains(*i)).cloned().collect();
        for (n, id) in self.liked.iter().enumerate() {
            // Not on the list, but new here or liked all the same: it stays behind the one it was behind.
            if !out.contains(id) && (known(id) || !self.remote_likes.contains(id)) {
                let at = self.liked[..n].iter().rev().find_map(|p| out.iter().position(|o| o == p)).map_or(0, |p| p + 1);
                out.insert(at, id.clone());
            }
        }
        let here = sure.iter().filter(|s| s.1).map(|s| s.0.clone());
        self.remote_likes = now.iter().cloned().chain(here).collect();
        self.liked = out;
    }

    /// Likes the account does not know of yet, and those it still has: oldest first, true to like.
    pub fn likes_owed(&self) -> Vec<(String, bool)> {
        let new = self.liked.iter().rev().filter(|i| !self.remote_likes.contains(*i) && !i.starts_with('/')).map(|i| (i.clone(), true));
        new.chain(self.remote_likes.iter().filter(|i| !self.liked.contains(i)).map(|i| (i.clone(), false))).collect()
    }

    /// `history` is newest first and replaces the previous import.
    pub fn merge_history(&mut self, history: &[Track], now: u64) {
        let ids = self.add(history);
        self.plays.retain(|p| !p.yt);
        // YouTube gives no play times, only the order. Songs played here have both and hold
        // the others in place.
        let mut at = now;
        let mut from_yt = vec![];
        for id in ids {
            match self.plays.iter().rev().find(|p| p.id == id && p.at <= at && at - p.at < 86400) {
                Some(p) => at = p.at,
                None => {
                    at = at.saturating_sub(210);
                    from_yt.push(Play { id, at, yt: true, owed: false });
                }
            }
        }
        self.plays.extend(from_yt);
        self.plays.sort_by_key(|p| p.at);
    }

    /// Forget what is known about the account; likes and history stay.
    pub fn part(&mut self) {
        (self.browser, self.account) = (None, None);
        self.remote_likes.clear();
        self.plays.iter_mut().for_each(|p| p.owed = false);
    }

    /// Drop what is no longer needed so the file stays small.
    pub fn prune(&mut self) {
        let extra = self.plays.len().saturating_sub(2000);
        self.plays.drain(..extra);
        let keep: HashSet<&String> = self.plays.iter().map(|p| &p.id).chain(&self.liked).collect();
        self.tracks.retain(|k, _| keep.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str) -> Track {
        Track { id: id.into(), title: id.into(), ..Default::default() }
    }

    #[test]
    fn like_sync_adds_removes_and_keeps_local() {
        let mut st = State::default();
        st.add(&[t("local")]);
        st.liked = vec!["local".into()];
        st.merge_likes(&[t("y1"), t("y2")], &[]);
        assert_eq!(st.liked, ["local", "y1", "y2"]);
        st.merge_likes(&[t("y2")], &[]);
        assert_eq!(st.liked, ["local", "y2"]);
    }

    #[test]
    fn likes_go_both_ways() {
        let ids = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let mut st = State { liked: ids("new kept a b"), remote_likes: ids("kept a b gone").into_iter().collect(), ..Default::default() };
        // There: c came, b went; kept is liked but never listed. Here: new came, gone went.
        st.merge_likes(&[t("c"), t("a"), t("gone"), t("a")], &[("kept".into(), true)]);
        assert_eq!(st.liked, ["new", "kept", "c", "a"]);
        assert_eq!(st.likes_owed(), [("new".into(), true), ("gone".into(), false)]);
        // Sent a moment ago, and the list does not show it yet: nothing comes back or gets lost.
        st.merge_likes(&[t("c"), t("a"), t("gone")], &[("kept".into(), true), ("new".into(), true), ("gone".into(), false)]);
        assert_eq!(st.liked, ["new", "kept", "c", "a"]);
        assert!(st.likes_owed().is_empty());
        // Files of this computer are nobody else's business.
        st.liked.push("/a.mp3".into());
        assert!(st.likes_owed().is_empty());
    }

    #[test]
    fn songs_played_elsewhere_fall_between_those_played_here() {
        let own = |id: &str, at| Play { id: id.into(), at, yt: false, owed: false };
        let mut st = State { plays: vec![own("x", 1000), own("y", 500_000), own("z", 509_000)], ..Default::default() };
        st.add(&["x", "y", "z"].map(t));
        // x was played here long ago and elsewhere just now.
        st.merge_history(&["x", "z", "phone", "y"].map(t), 510_000);
        assert_eq!(st.history().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["x", "z", "phone", "y"]);
    }

    #[test]
    fn history_import_does_not_pile_up() {
        let mut st = State::default();
        st.add(&[t("own"), t("unused")]);
        st.plays.push(Play { id: "own".into(), at: 1_800_000_000, yt: false, owed: false });
        st.merge_history(&[t("y1")], 1_800_000_000);
        st.merge_history(&[t("y1"), t("y2")], 1_800_000_000);
        st.prune();
        assert_eq!((st.plays.len(), st.tracks.len()), (3, 3));
        assert_eq!(st.history().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["own", "y1", "y2"]);
    }

    #[test]
    fn old_files_still_open() {
        let st: State = serde_json::from_str(r#"{"plays":[{"id":"a","at":1,"frac":0.5}],"weights":[1,2],"radio":{},"less":["b"],"volume":40}"#).unwrap();
        assert_eq!((st.plays.len(), st.volume), (1, 40));
    }
}
