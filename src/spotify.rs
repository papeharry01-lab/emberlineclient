//! Spotify backend: login, library, playback. Runs on its own thread; the UI only sees messages.
use std::{path::PathBuf, sync::{mpsc::Sender, Arc}};

use librespot::{
    core::{authentication::Credentials, cache::Cache, config::SessionConfig, session::Session, SpotifyUri},
    metadata::{audio::UniqueFields, Metadata, Playlist, Track},
    oauth::OAuthClientBuilder,
    playback::{
        audio_backend,
        config::{AudioFormat, PlayerConfig},
        mixer::{self, Mixer, MixerConfig},
        player::{Player, PlayerEvent},
    },
    protocol::playlist4_external::SelectedListContent,
};
use protobuf::Message;
use tokio::sync::mpsc::UnboundedReceiver;

pub enum Command {
    Open(String),
    PlayIndex(usize),
    Toggle,
    Next,
    Prev,
    Seek(u32),
    Volume(u16),
    Shuffle(bool),
}

#[derive(Clone, Default)]
pub struct Now {
    pub title: String,
    pub artists: String,
    pub album: String,
    pub duration_ms: u32,
}

pub enum Update {
    Status(String),
    Library(Vec<(String, String)>),
    Queue(Vec<String>),
    QueueName { index: usize, name: String },
    Track(Now),
    Cover(Vec<u8>),
    Position { ms: u32, playing: bool },
    Lyrics(Vec<(u32, String)>),
}

#[derive(Clone)]
pub struct Ui {
    pub tx: Sender<Update>,
    pub ctx: eframe::egui::Context,
}

impl Ui {
    pub fn send(&self, u: Update) {
        let _ = self.tx.send(u);
        self.ctx.request_repaint();
    }
}

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("Emberline")
}

/// The release app has no console, so problems are written here.
pub fn log(message: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("error.log")) {
        let _ = writeln!(f, "{message}");
    }
}

async fn login() -> anyhow::Result<Session> {
    let cache = Cache::new(Some(data_dir()), None, None, None)?;
    let config = SessionConfig::default();
    let creds = match cache.credentials() {
        Some(c) => c,
        None => {
            // Spotify's own login page opens in the browser; we never see the password.
            let client_id = config.client_id.clone();
            let token = tokio::task::spawn_blocking(move || {
                OAuthClientBuilder::new(&client_id, "http://127.0.0.1:8898/login", vec!["streaming", "playlist-read-private"])
                    .open_in_browser()
                    .with_custom_message("Signed in. You can close this tab and go back to Emberline.")
                    .build()?
                    .get_access_token()
            })
            .await??;
            Credentials::with_access_token(token.access_token)
        }
    };
    let session = Session::new(config, Some(cache));
    session.connect(creds, true).await?;
    Ok(session)
}

async fn playlists(session: &Session) -> anyhow::Result<Vec<(String, String)>> {
    let bytes = session.spclient().get_rootlist(0, Some(200)).await?;
    let list = SelectedListContent::parse_from_bytes(&bytes)?;
    let mut out = Vec::new();
    for item in list.contents.items.iter() {
        let Ok(uri) = SpotifyUri::from_uri(item.uri()) else { continue };
        if !matches!(uri, SpotifyUri::Playlist { .. }) {
            continue;
        }
        if let Ok(p) = Playlist::get(session, &uri).await {
            out.push((p.attributes.name.clone(), item.uri().to_string()));
        }
    }
    Ok(out)
}

/// Accepts `spotify:playlist:ID` or an open.spotify.com link.
pub fn parse_link(s: &str) -> Option<String> {
    let s = s.trim();
    if s.starts_with("spotify:") {
        return Some(s.to_string());
    }
    let path = s.split("open.spotify.com/").nth(1)?.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let [.., kind, id] = parts.as_slice() else { return None };
    Some(format!("spotify:{kind}:{id}"))
}

struct Queue {
    tracks: Vec<SpotifyUri>,
    index: usize,
    shuffle: bool,
    seed: u64,
}

impl Queue {
    fn step(&mut self, forward: bool) -> Option<SpotifyUri> {
        let n = self.tracks.len();
        if n == 0 {
            return None;
        }
        self.index = if self.shuffle && forward && n > 1 {
            // xorshift is plenty for shuffle
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            (self.index + 1 + (self.seed as usize % (n - 1))) % n
        } else if forward {
            (self.index + 1) % n
        } else {
            (self.index + n - 1) % n
        };
        self.tracks.get(self.index).cloned()
    }
}

async fn resolve(session: &Session, uri: &str) -> anyhow::Result<Vec<SpotifyUri>> {
    let uri = SpotifyUri::from_uri(uri)?;
    Ok(match uri {
        SpotifyUri::Track { .. } => vec![uri],
        SpotifyUri::Playlist { .. } => Playlist::get(session, &uri)
            .await?
            .contents
            .items
            .iter()
            .map(|i| i.id.clone())
            .filter(|u| matches!(u, SpotifyUri::Track { .. }))
            .collect(),
        SpotifyUri::Album { .. } => librespot::metadata::Album::get(session, &uri).await?.tracks().cloned().collect(),
        _ => anyhow::bail!("Paste a track, album or playlist link"),
    })
}

/// Fill in queue names a few at a time so a long playlist does not flood memory or the network.
async fn name_queue(session: Session, tracks: Vec<SpotifyUri>, ui: Ui) {
    for (index, uri) in tracks.iter().enumerate().take(200) {
        if let Ok(t) = Track::get(&session, uri).await {
            ui.send(Update::QueueName { index, name: t.name });
        }
    }
}

fn fetch_cover(url: String, ui: Ui) {
    std::thread::spawn(move || {
        let bytes = ureq::get(&url).call().and_then(|mut r| r.body_mut().read_to_vec());
        if let Ok(b) = bytes {
            ui.send(Update::Cover(b));
        }
    });
}

pub async fn run(mut rx: UnboundedReceiver<Command>, ui: Ui) {
    ui.send(Update::Status("Signing in. Check your browser.".into()));
    if let Err(e) = serve(&mut rx, &ui).await {
        log(&format!("{e:?}"));
        ui.send(Update::Status(format!("Error: {e}. Restart to try again.")));
    }
}

async fn serve(rx: &mut UnboundedReceiver<Command>, ui: &Ui) -> anyhow::Result<()> {
    let session = login().await?;
    let mixer: Arc<dyn Mixer> = mixer::find(None).ok_or_else(|| anyhow::anyhow!("no mixer"))?(MixerConfig::default())?;
    let backend = audio_backend::find(None).ok_or_else(|| anyhow::anyhow!("no audio output"))?;
    let player = Player::new(PlayerConfig::default(), session.clone(), mixer.get_soft_volume(), move || {
        backend(None, AudioFormat::default())
    });
    let mut events = player.get_player_event_channel();

    ui.send(Update::Status("Loading your playlists".into()));
    match playlists(&session).await {
        Ok(p) => {
            ui.send(Update::Library(p));
            ui.send(Update::Status(String::new()));
        }
        Err(e) => ui.send(Update::Status(format!("Could not load playlists ({e}). Paste a link instead."))),
    }

    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as u64 | 1;
    let mut q = Queue { tracks: vec![], index: 0, shuffle: false, seed };
    let mut playing = false;
    let mut naming: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        tokio::select! {
            cmd = rx.recv() => match cmd {
                None => return Ok(()),
                Some(Command::Open(uri)) => match resolve(&session, &uri).await {
                    Ok(tracks) if !tracks.is_empty() => {
                        q.tracks = tracks;
                        q.index = 0;
                        ui.send(Update::Queue(vec!["…".into(); q.tracks.len()]));
                        if let Some(h) = naming.take() { h.abort(); }
                        naming = Some(tokio::spawn(name_queue(session.clone(), q.tracks.clone(), ui.clone())));
                        player.load(q.tracks[0].clone(), true, 0);
                    }
                    Ok(_) => ui.send(Update::Status("Nothing playable there".into())),
                    Err(e) => ui.send(Update::Status(e.to_string())),
                },
                Some(Command::PlayIndex(i)) => if let Some(t) = q.tracks.get(i) {
                    q.index = i;
                    player.load(t.clone(), true, 0);
                },
                Some(Command::Toggle) => if playing { player.pause() } else { player.play() },
                Some(Command::Next) => if let Some(t) = q.step(true) { player.load(t, true, 0) },
                Some(Command::Prev) => if let Some(t) = q.step(false) { player.load(t, true, 0) },
                Some(Command::Seek(ms)) => player.seek(ms),
                Some(Command::Volume(v)) => mixer.set_volume(v),
                Some(Command::Shuffle(s)) => q.shuffle = s,
            },
            event = events.recv() => match event {
                None => anyhow::bail!("player stopped"),
                Some(PlayerEvent::Playing { position_ms, .. }) => {
                    playing = true;
                    ui.send(Update::Position { ms: position_ms, playing });
                }
                Some(PlayerEvent::Paused { position_ms, .. }) => {
                    playing = false;
                    ui.send(Update::Position { ms: position_ms, playing });
                }
                Some(PlayerEvent::Seeked { position_ms, .. } | PlayerEvent::PositionCorrection { position_ms, .. }) => {
                    ui.send(Update::Position { ms: position_ms, playing });
                }
                Some(PlayerEvent::EndOfTrack { .. } | PlayerEvent::Unavailable { .. }) => {
                    if let Some(t) = q.step(true) { player.load(t, true, 0) }
                }
                Some(PlayerEvent::TrackChanged { audio_item }) => {
                    let (artists, album) = match &audio_item.unique_fields {
                        UniqueFields::Track { artists, album, .. } => (
                            artists.0.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
                            album.clone(),
                        ),
                        _ => (vec![], String::new()),
                    };
                    let now = Now {
                        title: audio_item.name.clone(),
                        artists: artists.join(", "),
                        album,
                        duration_ms: audio_item.duration_ms,
                    };
                    // Middle size (about 300 px): sharp enough, a fraction of the memory of the large one.
                    if let Some(c) = audio_item.covers.iter().min_by_key(|c| (c.width - 300).abs()) {
                        fetch_cover(c.url.clone(), ui.clone());
                    }
                    let first_artist = artists.first().map(|s| s.to_string()).unwrap_or_default();
                    crate::lyrics::fetch(now.clone(), first_artist, ui.clone());
                    ui.send(Update::Track(now));
                }
                Some(_) => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn links() {
        use super::parse_link;
        assert_eq!(parse_link("https://open.spotify.com/playlist/abc?si=1").as_deref(), Some("spotify:playlist:abc"));
        assert_eq!(parse_link("https://open.spotify.com/intl-de/track/xyz").as_deref(), Some("spotify:track:xyz"));
        assert_eq!(parse_link("spotify:album:q").as_deref(), Some("spotify:album:q"));
        assert_eq!(parse_link("hello"), None);
    }
}
