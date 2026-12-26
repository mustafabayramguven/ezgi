//! What is kept between runs.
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
    pub volume: i64,
    /// Language of the interface; None: that of the computer.
    pub lang: Option<String>,
    /// Lyrics as a scrolling list instead of the stage.
    pub list_lyrics: bool,
    /// The stage without slopes, steps and huge words.
    pub plain_lyrics: bool,
    pub hide_menu: bool,
    pub hide_keys: bool,
    /// Coarse or fine picture; None: whatever this terminal can draw.
    pub coarse: Option<bool>,
    /// Seconds the lyrics of a song were moved by hand.
    pub offsets: HashMap<String, f64>,
}

impl Default for State {
    fn default() -> Self {
        State { tracks: HashMap::new(), plays: vec![], liked: vec![], remote_likes: HashSet::new(), browser: None, volume: 80, lang: None, list_lyrics: false, plain_lyrics: false, hide_menu: false, hide_keys: false, coarse: None, offsets: HashMap::new() }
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

    /// Take over the account's likes; a like removed there is removed here too.
    /// Likes that only ever existed here stay.
    pub fn merge_likes(&mut self, remote: &[Track]) {
        let ids = self.add(remote);
        let now: HashSet<String> = ids.iter().cloned().collect();
        let local: Vec<String> = self.liked.iter().filter(|i| !now.contains(*i) && !self.remote_likes.contains(*i)).cloned().collect();
        self.liked = local.into_iter().chain(ids).collect();
        self.remote_likes = now;
    }

    /// `history` is newest first and replaces the previous import.
    pub fn merge_history(&mut self, history: &[Track], now: u64) {
        let ids = self.add(history);
        self.plays.retain(|p| !p.yt);
        // shortcut: YouTube gives no play times, so space them 3 hours apart.
        let old = ids.into_iter().enumerate().map(|(i, id)| Play { id, at: now.saturating_sub((i as u64 + 1) * 3 * 3600), yt: true });
        self.plays.extend(old);
        self.plays.sort_by_key(|p| p.at);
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
        st.merge_likes(&[t("y1"), t("y2")]);
        assert_eq!(st.liked, ["local", "y1", "y2"]);
        st.merge_likes(&[t("y2")]);
        assert_eq!(st.liked, ["local", "y2"]);
    }

    #[test]
    fn history_import_does_not_pile_up() {
        let mut st = State::default();
        st.add(&[t("own"), t("unused")]);
        st.plays.push(Play { id: "own".into(), at: 1_800_000_000, yt: false });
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
