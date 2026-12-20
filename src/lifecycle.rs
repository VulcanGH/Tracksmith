//! Instance lock and authenticated local launch handoff. Browser requests cannot grant paths.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use utoipa::ToSchema;

#[derive(Serialize, Deserialize)]
pub struct Session {
    pub port: u16,
    pub token: String,
    pub launch_key: String,
}
pub struct Instance {
    _lock: File,
    dir: PathBuf,
}
impl Instance {
    pub fn acquire(dir: &Path) -> Result<Option<Self>> {
        std::fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("instance.lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self {
                _lock: lock,
                dir: dir.into(),
            })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    pub fn browser_token(&self) -> Result<String> {
        let path = self.dir.join("browser.key");
        match std::fs::read_to_string(&path) {
            Ok(value) => Ok(uuid::Uuid::parse_str(value.trim())
                .context("Invalid browser credential in browser.key")?
                .to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let token = uuid::Uuid::new_v4().to_string();
                let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
                file.write_all(token.as_bytes())?;
                file.as_file().sync_all()?;
                file.persist_noclobber(path)
                    .context("Saving browser credential")?;
                Ok(token)
            }
            Err(error) => Err(error).context("Reading browser credential"),
        }
    }
    pub fn publish(&self, session: &Session) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer(&mut file, session)?;
        file.as_file().sync_all()?;
        file.persist(self.dir.join("session.json"))?;
        Ok(())
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dir.join("session.json"));
    }
}
#[derive(Clone, Serialize, ToSchema)]
pub struct LaunchItem {
    pub id: String,
    pub path: String,
    pub folder: bool,
}
pub struct Desktop {
    pub launch_key: String,
    pub url: String,
    pub closing: AtomicBool,
    pub updating: AtomicBool,
    pub shutdown: tokio::sync::Notify,
    pending: Mutex<Vec<LaunchItem>>,
}
impl Desktop {
    pub fn new(url: String, launch_key: String) -> Self {
        Self {
            launch_key,
            url,
            closing: AtomicBool::new(false),
            updating: AtomicBool::new(false),
            shutdown: tokio::sync::Notify::new(),
            pending: Mutex::new(vec![]),
        }
    }
    pub fn enqueue(&self, path: &Path) -> Result<()> {
        ensure!(
            !self.closing.load(Ordering::SeqCst) && !self.updating.load(Ordering::SeqCst),
            "Tracksmith is shutting down"
        );
        // Use the same native-selection path validation without retaining a grant until explicit UI action.
        let canonical = crate::media::validate_selection(path)?;
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(pending.len() < 32, "Too many pending Explorer selections");
        pending.push(LaunchItem {
            id: uuid::Uuid::new_v4().to_string(),
            folder: canonical.is_dir(),
            path: canonical.display().to_string(),
        });
        Ok(())
    }
    pub fn pending(&self) -> Vec<LaunchItem> {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn selected(&self, id: &str) -> Result<LaunchItem> {
        self.pending()
            .into_iter()
            .find(|p| p.id == id)
            .context("Launch selection expired")
    }
    pub fn dismiss(&self, id: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|p| p.id != id);
    }
    pub fn stop(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.shutdown.notify_one();
    }
}
pub fn forward(dir: &Path, path: Option<&Path>, background: bool) -> Result<()> {
    let session = wait_for_instance(|| {
        let (session, stream) = connect(dir)?;
        let body = serde_json::json!({"path":path.map(|p|p.display().to_string())});
        let response = send(&session, stream, "launch", body, Duration::from_secs(3))?;
        ensure!(
            response.starts_with("HTTP/1.1 200 "),
            "Existing instance refused launch"
        );
        Ok(session)
    })?;
    if !background {
        crate::desktop::open_url(&format!(
            "http://127.0.0.1:{}/#token={}",
            session.port, session.token
        ))?;
    }
    Ok(())
}

pub fn forward_edit(dir: &Path, path: &Path) -> Result<usize> {
    let path = path.to_str().context("Unsupported media path")?;
    let (session, stream) = wait_for_instance(|| connect(dir))?;
    // Once submitted, a write may complete even if the connection is lost.
    let response = send(
        &session,
        stream,
        "edit",
        serde_json::json!({"path": path}),
        Duration::from_secs(900),
    )
    .context("Lost contact with Tracksmith. Check the file before retrying")?;
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .context("Invalid edit response. Check the file before retrying")?;
    if headers.starts_with("HTTP/1.1 200 ") {
        return Ok(serde_json::from_str(body)?);
    }
    if let Ok(error) = serde_json::from_str::<crate::api::ApiError>(body) {
        anyhow::bail!("{}", error.message);
    }
    anyhow::bail!("The running Tracksmith instance refused the edit. Check its version.")
}

fn wait_for_instance<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let mut last = None;
    for _ in 0..20 {
        match attempt() {
            Ok(result) => return Ok(result),
            Err(error) => last = Some(error),
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(last.unwrap()).context("Existing Tracksmith instance could not accept this launch")
}
fn connect(dir: &Path) -> Result<(Session, TcpStream)> {
    let session_path = dir.join("session.json");
    ensure!(
        std::fs::metadata(&session_path)?.len() <= 4096,
        "Invalid session file"
    );
    let session: Session = serde_json::from_slice(&std::fs::read(session_path)?)?;
    ensure!(session.port != 0, "Invalid session port");
    for value in [&session.token, &session.launch_key] {
        uuid::Uuid::parse_str(value)?;
    }
    let stream = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, session.port)),
        Duration::from_secs(2),
    )?;
    Ok((session, stream))
}

fn send(
    session: &Session,
    mut stream: TcpStream,
    action: &str,
    body: serde_json::Value,
    timeout: Duration,
) -> Result<String> {
    let body = serde_json::to_string(&body)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write!(
        stream,
        "POST /api/desktop/{action} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nX-Tracksmith-Launch: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        session.port,
        session.token,
        session.launch_key,
        body.len(),
        body
    )?;
    let mut response = String::new();
    stream.take(8192).read_to_string(&mut response)?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_token_survives_restart_and_is_scoped_to_the_config_dir() {
        let dir = tempfile::tempdir().unwrap();
        let instance = Instance::acquire(dir.path()).unwrap().unwrap();
        let token = instance.browser_token().unwrap();
        assert!(uuid::Uuid::parse_str(&token).is_ok());
        drop(instance);

        let restarted = Instance::acquire(dir.path()).unwrap().unwrap();
        assert_eq!(restarted.browser_token().unwrap(), token);

        let other_dir = tempfile::tempdir().unwrap();
        let other = Instance::acquire(other_dir.path()).unwrap().unwrap();
        assert_ne!(other.browser_token().unwrap(), token);
    }
}
