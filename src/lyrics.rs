//! Time-synced lyrics from LRCLIB (free, no key).
use crate::spotify::{Now, Ui, Update};

pub fn parse(lrc: &str) -> Vec<(u32, String)> {
    lrc.lines()
        .filter_map(|line| {
            let (stamp, text) = line.strip_prefix('[')?.split_once(']')?;
            let (min, sec) = stamp.split_once(':')?;
            let ms = min.parse::<u32>().ok()? * 60_000 + (sec.parse::<f32>().ok()? * 1000.0) as u32;
            Some((ms, text.trim().to_string()))
        })
        .collect()
}

pub fn fetch(now: Now, artist: String, ui: Ui) {
    ui.send(Update::Lyrics(vec![]));
    std::thread::spawn(move || {
        let body = ureq::get("https://lrclib.net/api/get")
            .header("User-Agent", "Emberline/0.1")
            .query("track_name", &now.title)
            .query("artist_name", &artist)
            .query("album_name", &now.album)
            .query("duration", (now.duration_ms / 1000).to_string())
            .call()
            .and_then(|mut r| r.body_mut().read_to_string());
        let synced = body
            .ok()
            .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
            .and_then(|v| v["syncedLyrics"].as_str().map(parse));
        if let Some(lines) = synced {
            ui.send(Update::Lyrics(lines));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn lrc() {
        let l = super::parse("[00:01.50] hello\n[ar:x]\n[01:02.00]world");
        assert_eq!(l, vec![(1500, "hello".into()), (62000, "world".into())]);
    }
}
