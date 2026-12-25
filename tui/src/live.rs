use crate::rpc::RuntimeClient;
use ox_protocol::ui::{History, HostProfile, Intent};
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRoot {
    pub socket: PathBuf,
    pub session_id: String,
    pub session_file: String,
    pub cwd: String,
    pub attached: bool,
    pub host: String,
    pub generation: String,
    pub legacy: bool,
    pub activity: Option<String>,
    pub shown: Option<bool>,
    pub controller_pid: Option<u32>,
}

impl LiveRoot {
    pub fn on_screen(&self) -> bool {
        match self.controller_pid {
            Some(pid) => pid == std::process::id() || self.shown != Some(false),
            None => self.attached,
        }
    }
}

pub fn named_client(bin: Option<&Path>, extra: &[String]) -> Result<Option<RuntimeClient>, String> {
    if !extra.windows(2).any(|pair| pair[0] == "--session") {
        return Ok(None);
    }
    named_in(&sockets_dir()?, extra, || {
        let resolved;
        let bin = match bin {
            Some(bin) => bin,
            None => { resolved = crate::resolve_runtime_bin()?; &resolved }
        };
        RuntimeClient::spawn_root(bin, extra)
    })
}

fn named_in(dir:&Path,extra:&[String],spawn:impl FnOnce()->Result<RuntimeClient,String>)->Result<Option<RuntimeClient>,String> {
    let Some(id) = session_id_from_extra(extra) else {
        return spawn().map(Some);
    };
    let requested=extra.windows(2).find(|pair|pair[0]=="--session").unwrap()[1].as_str();
    let file=if looks_like_uuid(requested) {None} else {
        Some(std::fs::canonicalize(requested).map_err(|error|format!("requested session file: {error}"))?)
    };
    if let Some(client)=attach_named(dir,&id,file.as_deref())? {
        return Ok(Some(client));
    }
    match spawn() {
        Ok(client) => Ok(Some(client)),
        Err(error) if error.contains(ox_protocol::session::LIVE_WRITER_REFUSAL) =>
            attach_named(dir,&id,file.as_deref())?.map(Some).ok_or(error),
        Err(error) => Err(error),
    }
}

pub fn writer_root(requested: &str) -> Result<Option<ox_protocol::ui::SessionReconnect>, String> {
    for dir in scan_dirs(sockets_dir()?, &effective_hosts()) {
        if let Some(owner) = writer_root_in(&dir, requested)? {
            return Ok(Some(owner));
        }
    }
    Ok(None)
}

fn writer_root_in(dir: &Path, requested: &str) -> Result<Option<ox_protocol::ui::SessionReconnect>, String> {
    let Some(id) = session_id_from_extra(&["--session".to_owned(), requested.to_owned()]) else {
        return Ok(None);
    };
    let file = if looks_like_uuid(requested) {
        None
    } else {
        Some(std::fs::canonicalize(requested).map_err(|error| format!("requested session file: {error}"))?)
    };
    Ok(named_owner_in(dir, &id, file.as_deref())?.map(|owner| ox_protocol::ui::SessionReconnect {
        socket_path: owner.socket.to_string_lossy().into_owned(),
        session_id: owner.session_id,
    }))
}

fn attach_named(dir:&Path,id:&str,file:Option<&Path>)->Result<Option<RuntimeClient>,String> {
    let Some(owner)=named_owner_in(dir,id,file)? else {return Ok(None);};
    RuntimeClient::connect_session_view(&owner.socket).map(Some)
}

fn named_profile_matches(profile:&HostProfile,id:&str,file:Option<&Path>)->bool {
    if profile.session.id!=id {return false;}
    match file {
        None=>true,
        Some(file)=>matches!(&profile.history,History::JournalFile {path}
            if profile.host.name=="ox-runtime" && profile.host.generation=="v0"
                && std::fs::canonicalize(path).ok().as_deref()==Some(file)),
    }
}

fn named_owner_in(dir:&Path,id:&str,file:Option<&Path>)->Result<Option<LiveRoot>,String> {
    let entries=match std::fs::read_dir(dir) {
        Ok(entries)=>entries,
        Err(error) if error.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(error)=>return Err(error.to_string()),
    };
    let mut paths:Vec<PathBuf>=entries.filter_map(|entry|entry.ok().map(|entry|entry.path()))
        .filter(|path|path.extension().and_then(|s|s.to_str())==Some("sock") && !is_leftover_surface(path))
        .collect();
    paths.sort();
    for path in paths {
        let Some(hello)=named_hello(&path,std::time::Instant::now()+Duration::from_secs(2)) else {continue;};
        let Ok(profile)=HostProfile::parse(&hello) else {continue;};
        if named_profile_matches(&profile,id,file) {
            if let Some(root)=probed(&path,&hello) {return Ok(Some(root));}
        }
    }
    Ok(None)
}

#[cfg(unix)]
fn named_hello(path:&Path,deadline:std::time::Instant)->Option<Value> {
    use std::io::Read;
    use rustix::net::{socket,AddressFamily,SocketAddrUnix,SocketType};
    let fd=socket(AddressFamily::UNIX,SocketType::STREAM,None).ok()?;
    rustix::io::fcntl_setfd(&fd,rustix::io::FdFlags::CLOEXEC).ok()?;
    let mut stream=std::os::unix::net::UnixStream::from(fd);
    stream.set_nonblocking(true).ok()?;
    let address=SocketAddrUnix::new(path).ok()?;
    match rustix::net::connect(&stream,&address) {
        Ok(())|Err(rustix::io::Errno::INPROGRESS)=>{},
        Err(_)=>return None,
    }
    let mut raw=Vec::new();
    loop {
        if std::time::Instant::now()>=deadline {return None;}
        let mut byte=[0u8;1];
        match stream.read(&mut byte) {
            Ok(0)=>return None,
            Ok(_) if byte[0]==b'\n'=>break,
            Ok(_)=>raw.push(byte[0]),
            Err(error) if matches!(error.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::Interrupted)=>std::thread::sleep(Duration::from_millis(2)),
            Err(_)=>return None,
        }
    }
    let hello=serde_json::from_slice(&raw).ok()?;
    let _=stream.write_all(b"{\"type\":\"probe\"}\n");
    Some(hello)
}

#[cfg(not(unix))]
fn named_hello(path: &Path, deadline: std::time::Instant) -> Option<Value> {
    let remaining = deadline.saturating_duration_since(std::time::Instant::now()).max(Duration::from_millis(50));
    let mut stream = connect_tcp_descriptor(path, remaining).ok()?;
    let _ = stream.set_read_timeout(Some(remaining));
    let _ = stream.set_write_timeout(Some(remaining));
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut raw = String::new();
    if reader.read_line(&mut raw).ok()? == 0 {
        return None;
    }
    let hello = serde_json::from_str(raw.trim()).ok()?;
    let _ = stream.write_all(b"{\"type\":\"probe\"}\n");
    Some(hello)
}

const OWN_HOST: &str = "OX";

pub(crate) fn host_name(root: &LiveRoot) -> String {
    match (root.host.as_str(), root.generation.as_str()) {
        ("ox-runtime", "v0") | ("oxv1-client", "v1") => OWN_HOST.to_owned(),
        _ => root.host.clone(),
    }
}

pub(crate) fn is_oxv1_flavor(flavor: &str) -> bool {
    matches!(flavor, "oxv1-cli" | "oxv1-child")
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))))
        .find(|candidate| candidate.is_absolute() && candidate.is_file())
}

fn own_runtime() -> Option<PathBuf> {
    static OWN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    OWN.get_or_init(|| {
        crate::resolve_runtime_bin_for_launch(true).ok().or_else(|| on_path(&["oxnet", "oxv1-client"]))
    })
    .clone()
}

#[cfg(unix)]
const LONGEST_HOST_SOCKET: usize = 100;
#[cfg(windows)]
const LONGEST_HOST_SOCKET: usize = 240;
const SHORTEST_HOST_SOCKET: &str = "~000000000000000000000000000.sock";

fn host_sockets() -> Vec<PathBuf> {
    let usual = ox_protocol::paths::home_directory().map(|home| ox_protocol::paths::host_root(&home).join("roots"));
    std::env::var_os("OXV1_ROOT_SOCKET_DIR")
        .or_else(|| std::env::var_os("OX_ROOT_SOCKET_DIR"))
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| usual.as_deref().and_then(sockets_of_a_long_path))
        .into_iter()
        .chain(usual)
        .collect()
}

fn sockets_of_a_long_path(usual: &Path) -> Option<PathBuf> {
    let fits = |dir: &Path| dir.join(SHORTEST_HOST_SOCKET).as_os_str().len() <= LONGEST_HOST_SOCKET;
    if fits(usual) { return None; }
    #[cfg(unix)]
    let name = format!("oxv1-roots-{}", rustix::process::geteuid().as_raw());
    #[cfg(windows)]
    let name = "oxv1-roots";
    let temporary = std::env::temp_dir().join(&name);
    Some(if fits(&temporary) { temporary } else { Path::new("/tmp").join(name) })
}

pub(crate) fn effective_hosts() -> crate::settings::Hosts {
    let hosts = crate::settings::hosts();
    if !hosts.declared.is_empty() {
        return hosts;
    }
    let own = own_runtime().map(|bin| crate::settings::DeclaredHost { name: OWN_HOST.to_owned(), bin, sockets: None });
    crate::settings::Hosts { declared: own.into_iter().collect(), default: hosts.default }
}

pub fn bin_for_provider(provider: &str, fallback: &Path) -> Option<PathBuf> {
    matches!(provider, "ox" | "oxv1").then(|| own_bin(fallback))
}

pub(crate) fn own_bin(fallback: &Path) -> PathBuf {
    effective_hosts().ordered().first().map_or_else(|| fallback.to_path_buf(), |host| host.bin.clone())
}

pub(crate) fn offered_hosts() -> Vec<(String, String)> {
    effective_hosts()
        .ordered()
        .into_iter()
        .map(|host| (host.name.clone(), host.bin.to_string_lossy().into_owned()))
        .collect()
}

pub(crate) fn declared_bin(name: &str) -> Option<PathBuf> {
    effective_hosts().declared.into_iter().find(|host| host.name == name).map(|host| host.bin)
}

pub(crate) const STALE_ROOT: &str = "(pre-profile runtime · x to stop)";

#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub roots: Vec<LiveRoot>,
    pub inputs: Vec<PathBuf>,
}

const LEFTOVER_SURFACE_SUFFIX: &str = ".native.sock";

fn is_leftover_surface(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(LEFTOVER_SURFACE_SUFFIX))
}

pub fn list_living() -> Result<Vec<LiveRoot>, String> {
    survey().map(|listing| listing.roots)
}

pub fn survey() -> Result<Listing, String> {
    Ok(survey_in(&scan_dirs(sockets_dir()?, &effective_hosts())))
}

fn scan_dirs(default: PathBuf, hosts: &crate::settings::Hosts) -> Vec<PathBuf> {
    let extra=std::env::var_os("OX_RUNTIME_SOCKETS");
    scan_dirs_with(default,hosts,extra.as_deref())
}
fn scan_dirs_with(default:PathBuf,hosts:&crate::settings::Hosts,extra:Option<&std::ffi::OsStr>)->Vec<PathBuf>{
    let mut dirs=vec![default];
    for dir in host_sockets(){if !dirs.contains(&dir){dirs.push(dir);}}
    if let Some(paths)=extra{for dir in std::env::split_paths(paths){if !dir.as_os_str().is_empty()&&!dirs.contains(&dir){dirs.push(dir);}}}
    for dir in hosts.socket_dirs(){if !dirs.contains(&dir){dirs.push(dir);}}
    dirs
}

fn survey_in(dirs: &[PathBuf]) -> Listing {
    let mut roots = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("sock") {
                continue;
            }
            if is_leftover_surface(&path) {
                continue;
            }
            if let Some(root) = look(&path) {
                roots.push(root);
            }
        }
    }
    roots.sort_by(|a, b| a.cwd.cmp(&b.cwd).then(a.session_id.cmp(&b.session_id)));
    Listing { roots, inputs: dirs.to_vec() }
}

fn look(socket: &Path) -> Option<LiveRoot> {
    let (hello, stream) = hello_of(socket).ok()?;
    ask(stream, &Intent::Probe).ok()?;
    probed(socket, &hello)
}

fn probed(socket: &Path, hello: &Value) -> Option<LiveRoot> {
    let activity = hello["activity"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    match HostProfile::parse(hello) {
        Ok(profile) => Some(LiveRoot {
            socket: socket.to_path_buf(),
            session_id: profile.session.id,
            session_file: match profile.history {
                History::JournalFile { path } => path,
                History::Paged | History::Pushed | History::Unknown => String::new(),
            },
            cwd: profile.session.cwd,
            attached: profile.session.attached,
            host: profile.host.name,
            generation: profile.host.generation,
            legacy: false,
            activity,
            shown: hello["controller"]["shown"].as_bool(),
            controller_pid: hello["controller"]["peer"]["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()),
        }),
        Err(_) if hello["type"] == "hello" && hello.get("protocol").is_none() => Some(LiveRoot {
            socket: socket.to_path_buf(),
            session_id: hello["sessionId"].as_str().unwrap_or_default().to_owned(),
            session_file: hello["sessionFile"].as_str().unwrap_or_default().to_owned(),
            cwd: hello["cwd"].as_str().unwrap_or_default().to_owned(),
            attached: hello["attached"].as_bool().unwrap_or(false),
            host: String::new(),
            generation: String::new(),
            legacy: true,
            activity,
            shown: None,
            controller_pid: None,
        }),
        Err(_) => None,
    }
}

pub fn shutdown(socket: &Path) -> Result<(), String> {
    let _ = handshake(socket, &Intent::Shutdown)?;
    Ok(())
}

fn handshake(socket: &Path, intent: &Intent) -> Result<Value, String> {
    let (hello, stream) = hello_of(socket)?;
    ask(stream, intent)?;
    Ok(hello)
}

#[cfg(unix)]
type Peer = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type Peer = std::net::TcpStream;

#[cfg(not(unix))]
pub(crate) fn connect_tcp_descriptor(path: &Path, timeout: Duration) -> Result<std::net::TcpStream, String> {
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
    let body = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let descriptor: Value = serde_json::from_str(body.trim()).map_err(|error| error.to_string())?;
    let port = u16::try_from(descriptor["port"].as_u64().ok_or("missing port")?)
        .map_err(|_| "invalid port".to_owned())?;
    let token = descriptor["token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or("missing token")?;
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout).map_err(|error| error.to_string())?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(timeout));
    let auth = serde_json::json!({ "type": "auth", "token": token });
    let mut line = serde_json::to_vec(&auth).map_err(|error| error.to_string())?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .and_then(|()| stream.flush())
        .map_err(|error| error.to_string())?;
    Ok(stream)
}

fn hello_of(socket: &Path) -> Result<(Value, Peer), String> {
    #[cfg(not(unix))]
    let stream = connect_tcp_descriptor(socket, Duration::from_secs(2))?;
    #[cfg(unix)]
    let stream = Peer::connect(socket).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
    let mut hello = String::new();
    reader
        .read_line(&mut hello)
        .map_err(|error| error.to_string())?;
    let value: Value =
        serde_json::from_str(hello.trim()).map_err(|error| error.to_string())?;
    Ok((value, stream))
}

fn ask(mut stream: Peer, intent: &Intent) -> Result<(), String> {
    let line = intent.raw_line()?;
    stream
        .write_all(line.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|error| error.to_string())
}

fn sockets_dir() -> Result<PathBuf, String> {
    let home = ox_protocol::paths::home_directory().ok_or("HOME or USERPROFILE required")?;
    Ok(ox_protocol::paths::configured_runtime_sockets(&home))
}

fn session_id_from_extra(extra: &[String]) -> Option<String> {
    let value = extra.windows(2).find_map(|pair| {
        (pair[0] == "--session").then_some(pair[1].as_str())
    })?;
    if looks_like_uuid(value) {
        return Some(value.to_owned());
    }
    Path::new(value)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once('_').map(|(_, id)| id))
        .filter(|id| looks_like_uuid(id))
        .map(str::to_owned)
}

fn looks_like_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes.iter().enumerate().all(|(index, byte)| {
            matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit()
        })
}

