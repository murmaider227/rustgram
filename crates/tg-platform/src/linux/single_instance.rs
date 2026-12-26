//! Single-instance lock and activation IPC over a lock file and a Unix socket.
//!
//! Port of the local-socket protocol in `Telegram/SourceFiles/core/sandbox.cpp`
//! (`QLockFile` + `QLocalServer`): the same `CMD:`/`RES:` texts as on Windows.

use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sha1::{Digest, Sha1};

use crate::error::{PlatformError, Result};
use crate::single_instance::{
    AcquireResult, InstanceActivation, InstanceResponse, MAX_IPC_BUFFER_BYTES, SingleInstanceGuard,
    encode_activation_commands, encode_response, parse_activation_commands, parse_response,
};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a second start waits for a first one that holds the lock but does not listen yet.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const RETRY_STEP: Duration = Duration::from_millis(50);

type ActivationHandler = Arc<dyn Fn(InstanceActivation) -> InstanceResponse + Send + Sync>;

/// Keeps the lock file locked and the listener thread running.
pub(crate) struct GuardInner {
    _lock: File,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for GuardInner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the thread out of `accept`.
        let _ = UnixStream::connect(&self.socket);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// A folder only this user can enter: `$XDG_RUNTIME_DIR`, else one of our own in the temp folder.
fn runtime_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && dir.is_absolute()
        && dir.is_dir()
    {
        return Ok(dir);
    }
    let uid = std::fs::metadata("/proc/self")?.uid();
    let dir = std::env::temp_dir().join(format!("rustgram-{uid}"));
    match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err.into()),
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.permissions().mode() & 0o077 != 0 {
        return Err(PlatformError::Ipc(format!(
            "{} is not a private folder of this user",
            dir.display()
        )));
    }
    Ok(dir)
}

/// Socket paths are limited to 107 bytes, so the instance name goes in as a hash.
fn base_name(instance_name: &str) -> String {
    let digest = Sha1::digest(instance_name.as_bytes());
    let hex: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    format!("rustgram-{hex}")
}

pub(crate) fn acquire(
    instance_name: &str,
    activation: &InstanceActivation,
    on_activate: ActivationHandler,
) -> Result<AcquireResult> {
    acquire_in(&runtime_dir()?, instance_name, activation, on_activate)
}

pub(crate) fn acquire_in(
    dir: &Path,
    instance_name: &str,
    activation: &InstanceActivation,
    on_activate: ActivationHandler,
) -> Result<AcquireResult> {
    let base = base_name(instance_name);
    let socket = dir.join(format!("{base}.sock"));
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(dir.join(format!("{base}.lock")))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Ok(AcquireResult::Secondary {
                response: notify_primary(&socket, activation),
            });
        }
        Err(TryLockError::Error(err)) => return Err(err.into()),
    }
    // We hold the lock, so a socket file here is left over from a process that died.
    match std::fs::remove_file(&socket) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = std::thread::Builder::new()
        .name("single-instance".to_owned())
        .spawn({
            let stop = Arc::clone(&stop);
            move || listen(&listener, &stop, &on_activate)
        })?;
    Ok(AcquireResult::Primary(SingleInstanceGuard {
        inner: Some(GuardInner {
            _lock: lock,
            socket,
            stop,
            thread: Some(thread),
        }),
    }))
}

fn listen(listener: &UnixListener, stop: &AtomicBool, on_activate: &ActivationHandler) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            return;
        }
        match stream {
            Ok(stream) => {
                if let Err(err) = serve(stream, on_activate) {
                    tracing::warn!("single instance: a second start was not served: {err}");
                }
            }
            Err(err) => {
                tracing::warn!("single instance: accept failed: {err}");
                std::thread::sleep(RETRY_STEP);
            }
        }
    }
}

fn serve(mut stream: UnixStream, on_activate: &ActivationHandler) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut data = Vec::new();
    (&stream)
        .take(MAX_IPC_BUFFER_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    if data.is_empty() || data.len() > MAX_IPC_BUFFER_BYTES {
        return Ok(());
    }
    let activation = parse_activation_commands(&String::from_utf8_lossy(&data));
    let response = on_activate(activation);
    stream.write_all(encode_response(response).as_bytes())
}

fn notify_primary(socket: &Path, activation: &InstanceActivation) -> Option<InstanceResponse> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut stream = loop {
        match UnixStream::connect(socket) {
            Ok(stream) => break stream,
            Err(err) if Instant::now() >= deadline => {
                tracing::warn!("single instance: the running copy does not answer: {err}");
                return None;
            }
            Err(_) => std::thread::sleep(RETRY_STEP),
        }
    };
    let exchange = |stream: &mut UnixStream| -> std::io::Result<String> {
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        stream.write_all(encode_activation_commands(activation).as_bytes())?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = String::new();
        (&*stream).take(256).read_to_string(&mut answer)?;
        Ok(answer)
    };
    match exchange(&mut stream) {
        Ok(answer) => parse_response(&answer),
        Err(err) => {
            tracing::warn!("single instance: no answer from the running copy: {err}");
            None
        }
    }
}

/// Waits until process `process_id` is gone.
pub(crate) fn wait_for_process_exit(process_id: u32, timeout: Duration) -> bool {
    let path = PathBuf::from(format!("/proc/{process_id}"));
    let deadline = Instant::now() + timeout;
    while path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(RETRY_STEP);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn handler(seen: &Arc<Mutex<Vec<InstanceActivation>>>) -> ActivationHandler {
        let seen = Arc::clone(seen);
        Arc::new(move |activation| {
            seen.lock().unwrap().push(activation);
            InstanceResponse {
                process_id: 42,
                window_id: 7,
            }
        })
    }

    #[test]
    fn second_start_reaches_the_first_and_the_lock_is_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let none = InstanceActivation::default();
        let first = acquire_in(dir.path(), "a", &none, handler(&seen)).unwrap();
        assert!(matches!(first, AcquireResult::Primary(_)));

        let open = InstanceActivation {
            urls: vec!["tg://resolve?domain=test".to_owned()],
            show: true,
            ..InstanceActivation::default()
        };
        let AcquireResult::Secondary { response } =
            acquire_in(dir.path(), "a", &open, handler(&seen)).unwrap()
        else {
            panic!("the second start must not become the primary instance");
        };
        assert_eq!(
            response,
            Some(InstanceResponse {
                process_id: 42,
                window_id: 7
            })
        );
        assert_eq!(*seen.lock().unwrap(), vec![open]);

        let other = acquire_in(dir.path(), "b", &none, handler(&seen)).unwrap();
        assert!(matches!(other, AcquireResult::Primary(_)));

        drop(first);
        let again = acquire_in(dir.path(), "a", &none, handler(&seen)).unwrap();
        assert!(matches!(again, AcquireResult::Primary(_)));
    }

    #[test]
    fn a_socket_left_by_a_dead_process_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(format!("{}.sock", base_name("a")));
        drop(UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let first = acquire_in(
            dir.path(),
            "a",
            &InstanceActivation::default(),
            handler(&seen),
        )
        .unwrap();
        assert!(matches!(first, AcquireResult::Primary(_)));
    }
}
