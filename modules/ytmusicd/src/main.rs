//! Phase 4: local-file playback only. Stream resolution belongs to Phase 5.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    env,
    error::Error,
    fs::{self, OpenOptions},
    hash::{Hash, Hasher},
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::UnixStream,
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use zbus::{
    blocking::{connection::Builder, Connection, Proxy},
    zvariant::{OwnedObjectPath, OwnedValue},
};

const NAME: &str = "org.mpris.MediaPlayer2.ytmusicd";
const PATH: &str = "/org/mpris/MediaPlayer2";

#[derive(Clone, Default, Serialize, Deserialize)]
struct Bookmark {
    path: PathBuf,
    position_us: i64,
    #[serde(default)]
    queue: Vec<PathBuf>,
}

fn track_id(path: &PathBuf) -> OwnedObjectPath {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    OwnedObjectPath::try_from(format!("/org/lumen/track/t{:x}", hash.finish())).unwrap()
}

struct State {
    bookmark: Option<Bookmark>,
    status: &'static str,
    position_us: i64,
    duration_us: i64,
}

struct Backend {
    socket: PathBuf,
    bookmark_file: PathBuf,
    state: Mutex<State>,
}

impl Backend {
    fn command(&self, args: Json) -> Result<Json, String> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|e| e.to_string())?;
        writeln!(stream, "{}", json!({"command": args, "request_id": 1}))
            .map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream);
        loop {
            let mut response = String::new();
            if reader.read_line(&mut response).map_err(|e| e.to_string())? == 0 {
                return Err("mpv closed IPC".into());
            }
            let reply: Json = serde_json::from_str(&response).map_err(|e| e.to_string())?;
            if reply["request_id"] != 1 {
                continue;
            } // mpv emits asynchronous events too.
            if reply["error"] != "success" {
                return Err(format!("mpv: {}", reply["error"]));
            }
            return Ok(reply["data"].clone());
        }
    }

    fn persist(&self, bookmark: &Bookmark) -> Result<(), String> {
        let temp = self.bookmark_file.with_extension("json.tmp");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec(bookmark).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        fs::rename(temp, &self.bookmark_file).map_err(|e| e.to_string())
    }

    fn open(&self, path: &str) -> Result<(), String> {
        self.open_with_queue(path, Vec::new())
    }

    fn open_with_queue(&self, path: &str, queue: Vec<PathBuf>) -> Result<(), String> {
        let path = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if !path.is_file() {
            return Err("not a local file".into());
        }
        let name = path.to_str().ok_or("non-UTF8 path")?;
        self.command(json!(["loadfile", name, "replace"]))?;
        self.command(json!(["set_property", "pause", false]))?;
        let bookmark = Bookmark {
            path,
            position_us: 0,
            queue,
        };
        let mut state = self.state.lock().unwrap();
        state.bookmark = Some(bookmark.clone());
        state.position_us = 0;
        state.duration_us = 0;
        state.status = "Playing";
        self.persist(&bookmark)
    }

    fn enqueue(&self, path: &str) -> Result<(), String> {
        let path = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if !path.is_file() {
            return Err("not a local file".into());
        }
        let mut state = self.state.lock().unwrap();
        if let Some(ref mut bookmark) = state.bookmark {
            bookmark.queue.push(path);
            self.persist(bookmark)
        } else {
            drop(state);
            self.open(path.to_str().ok_or("non-UTF8 path")?)
        }
    }

    fn next(&self) -> Result<(), String> {
        let next = {
            let state = self.state.lock().unwrap();
            state.bookmark.as_ref().and_then(|b| {
                b.queue
                    .split_first()
                    .map(|(first, rest)| (first.clone(), rest.to_vec()))
            })
        };
        if let Some((path, queue)) = next {
            self.open_with_queue(path.to_str().ok_or("non-UTF8 path")?, queue)?;
        }
        Ok(())
    }

    fn refresh(&self) -> Result<bool, String> {
        let position = self
            .command(json!(["get_property", "time-pos"]))
            .unwrap_or(Json::Null);
        let duration = self
            .command(json!(["get_property", "duration"]))
            .unwrap_or(Json::Null);
        let paused = self.command(json!(["get_property", "pause"]))?;
        let mut state = self.state.lock().unwrap();
        let old_status = state.status;
        let old_duration = state.duration_us;
        // mpv reports null when no file is loaded (or at EOF).
        state.status = if position.is_null() {
            "Stopped"
        } else if paused == true {
            "Paused"
        } else {
            "Playing"
        };
        state.duration_us = duration
            .as_f64()
            .map(|s| (s * 1_000_000.0) as i64)
            .unwrap_or(0);
        if let Some(seconds) = position.as_f64() {
            let position_us = (seconds * 1_000_000.0) as i64;
            state.position_us = position_us;
            if let Some(ref mut bookmark) = state.bookmark {
                bookmark.position_us = position_us;
                self.persist(bookmark)?;
            }
        }
        Ok(old_status != state.status || old_duration != state.duration_us)
    }

    fn wait_loaded(&self) -> Result<(), String> {
        for _ in 0..50 {
            if self
                .command(json!(["get_property", "time-pos"]))
                .ok()
                .and_then(|p| p.as_f64())
                .is_some()
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("mpv could not load saved track".into())
    }
}

#[derive(Clone)]
struct Player(Arc<Backend>);

impl Player {
    fn metadata_map(&self) -> HashMap<String, OwnedValue> {
        let state = self.0.state.lock().unwrap();
        let mut map = HashMap::new();
        if let Some(bookmark) = &state.bookmark {
            map.insert(
                "mpris:trackid".into(),
                OwnedValue::try_from(zbus::zvariant::Value::from(track_id(&bookmark.path)))
                    .unwrap(),
            );
            map.insert("mpris:length".into(), OwnedValue::from(state.duration_us));
            map.insert(
                "xesam:title".into(),
                OwnedValue::from(zbus::zvariant::Str::from(
                    bookmark
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .as_ref(),
                )),
            );
        }
        map
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) -> zbus::fdo::Result<()> {
        let saved = {
            let state = self.0.state.lock().unwrap();
            if state.status == "Stopped" {
                state.bookmark.clone()
            } else {
                None
            }
        };
        if let Some(bookmark) = saved {
            self.0
                .command(json!(["loadfile", bookmark.path, "replace"]))
                .map_err(zbus::fdo::Error::Failed)?;
            self.0.wait_loaded().map_err(zbus::fdo::Error::Failed)?;
            self.0
                .command(json!([
                    "set_property",
                    "time-pos",
                    bookmark.position_us as f64 / 1_000_000.0
                ]))
                .map_err(zbus::fdo::Error::Failed)?;
        }
        if self.0.state.lock().unwrap().bookmark.is_some() {
            self.0
                .command(json!(["set_property", "pause", false]))
                .map_err(zbus::fdo::Error::Failed)?;
        }
        Ok(())
    }
    fn pause(&self) -> zbus::fdo::Result<()> {
        self.0
            .command(json!(["set_property", "pause", true]))
            .map_err(zbus::fdo::Error::Failed)?;
        self.0.refresh().map_err(zbus::fdo::Error::Failed)?;
        Ok(())
    }
    fn play_pause(&self) -> zbus::fdo::Result<()> {
        if self.playback_status() == "Playing" {
            self.pause()
        } else {
            self.play()
        }
    }
    fn stop(&self) -> zbus::fdo::Result<()> {
        self.pause()?;
        self.0
            .command(json!(["stop"]))
            .map_err(zbus::fdo::Error::Failed)?;
        self.0.state.lock().unwrap().status = "Stopped";
        Ok(())
    }
    fn next(&self) -> zbus::fdo::Result<()> {
        self.0.next().map_err(zbus::fdo::Error::Failed)
    }
    fn previous(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn seek(&self, offset: i64) -> zbus::fdo::Result<()> {
        let position = self.position().saturating_add(offset).max(0);
        self.0
            .command(json!([
                "set_property",
                "time-pos",
                position as f64 / 1_000_000.0
            ]))
            .map_err(zbus::fdo::Error::Failed)?;
        self.0.refresh().map_err(zbus::fdo::Error::Failed)?;
        Ok(())
    }
    fn set_position(&self, track_id: OwnedObjectPath, position: i64) -> zbus::fdo::Result<()> {
        if self
            .0
            .state
            .lock()
            .unwrap()
            .bookmark
            .as_ref()
            .is_some_and(|b| track_id == crate::track_id(&b.path))
        {
            let position = position.max(0);
            self.0
                .command(json!([
                    "set_property",
                    "time-pos",
                    position as f64 / 1_000_000.0
                ]))
                .map_err(zbus::fdo::Error::Failed)?;
            self.0.refresh().map_err(zbus::fdo::Error::Failed)?;
        }
        Ok(())
    }
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        self.0.state.lock().unwrap().status
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.metadata_map()
    }
    #[zbus(property)]
    fn position(&self) -> i64 {
        self.0.state.lock().unwrap().position_us
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.state.lock().unwrap().bookmark.is_some()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.can_play()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.can_play()
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0
            .state
            .lock()
            .unwrap()
            .bookmark
            .as_ref()
            .is_some_and(|b| !b.queue.is_empty())
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }
}

struct Root;
#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {} // Session service lifecycle is managed by systemd.
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Lumen Music"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&str> {
        vec!["file"]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&str> {
        vec![]
    }
}

struct Music(Arc<Backend>);
#[zbus::interface(name = "org.lumen.Music")]
impl Music {
    fn open(&self, path: &str) -> zbus::fdo::Result<()> {
        self.0.open(path).map_err(zbus::fdo::Error::Failed)
    }
    fn enqueue(&self, path: &str) -> zbus::fdo::Result<()> {
        self.0.enqueue(path).map_err(zbus::fdo::Error::Failed)
    }
}

fn state_dir() -> PathBuf {
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/state")
        })
        .join("lumen")
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().collect();
    if args.len() == 3 && (args[1] == "open" || args[1] == "enqueue") {
        let conn = Connection::session()?;
        let proxy = Proxy::new(&conn, NAME, PATH, "org.lumen.Music")?;
        proxy.call::<_, _, ()>(if args[1] == "open" { "Open" } else { "Enqueue" }, &args[2])?;
        return Ok(());
    }
    if args.len() != 1 {
        return Err("usage: ytmusicd [open|enqueue LOCAL_FILE]".into());
    }

    let dir = state_dir();
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let bookmark_file = dir.join("music-bookmark.json");
    let bookmark: Option<Bookmark> = fs::read(&bookmark_file)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok());
    let runtime = PathBuf::from(env::var("XDG_RUNTIME_DIR")?);
    let socket = runtime.join(format!("ytmusicd-{}.sock", std::process::id()));
    let mut mpv = Command::new("mpv")
        .args([
            "--no-config",
            "--no-video",
            "--idle=yes",
            "--pause=yes",
            "--ao=pipewire",
        ])
        .arg(format!("--input-ipc-server={}", socket.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;
    let backend = Arc::new(Backend {
        socket: socket.clone(),
        bookmark_file,
        state: Mutex::new(State {
            bookmark: bookmark.clone(),
            status: "Stopped",
            position_us: 0,
            duration_us: 0,
        }),
    });
    let ready = (0..50).any(|_| {
        if socket.exists() {
            true
        } else {
            thread::sleep(Duration::from_millis(100));
            false
        }
    });
    if !ready {
        return Err("mpv IPC did not start".into());
    }
    if let Some(saved) = bookmark.filter(|b| b.path.is_file()) {
        backend.command(json!(["loadfile", saved.path, "replace"]))?;
        backend.wait_loaded()?;
        backend.command(json!([
            "set_property",
            "time-pos",
            saved.position_us as f64 / 1_000_000.0
        ]))?;
        backend.refresh()?;
    }

    let player = Player(backend.clone());
    let conn = Builder::session()?
        .name(NAME)?
        .serve_at(PATH, Root)?
        .serve_at(PATH, player.clone())?
        .serve_at(PATH, Music(backend.clone()))?
        .build()?;
    let mut previous = {
        let state = backend.state.lock().unwrap();
        (
            state.status,
            state.duration_us,
            state.bookmark.as_ref().map(|b| b.path.clone()),
            state.bookmark.as_ref().is_some_and(|b| !b.queue.is_empty()),
        )
    };
    let mut last_position = backend.state.lock().unwrap().position_us;
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(1));
        if backend.refresh().is_ok() {
            let (current, position) = {
                let state = backend.state.lock().unwrap();
                (
                    (
                        state.status,
                        state.duration_us,
                        state.bookmark.as_ref().map(|b| b.path.clone()),
                        state.bookmark.as_ref().is_some_and(|b| !b.queue.is_empty()),
                    ),
                    state.position_us,
                )
            };
            if (position - last_position).abs() > 2_000_000 && current.2 == previous.2 {
                let _ = conn.emit_signal(
                    None::<&str>,
                    PATH,
                    "org.mpris.MediaPlayer2.Player",
                    "Seeked",
                    &(position,),
                );
            }
            last_position = position;
            if current == previous {
                continue;
            }
            previous = current;
            let properties = HashMap::from([
                (
                    "PlaybackStatus",
                    OwnedValue::from(zbus::zvariant::Str::from(player.playback_status())),
                ),
                (
                    "Metadata",
                    OwnedValue::try_from(zbus::zvariant::Value::from(player.metadata_map()))
                        .unwrap(),
                ),
                ("CanGoNext", OwnedValue::from(player.can_go_next())),
                ("CanPlay", OwnedValue::from(player.can_play())),
            ]);
            let _ = conn.emit_signal(
                None::<&str>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    "org.mpris.MediaPlayer2.Player",
                    properties,
                    Vec::<String>::new(),
                ),
            );
        }
    });
    // Keep child owned and detect unexpected mpv exit rather than advertising a dead player.
    loop {
        if let Some(status) = mpv.try_wait()? {
            return Err(format!("mpv exited: {status}").into());
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ytmusicd: {e}");
        std::process::exit(1);
    }
}
