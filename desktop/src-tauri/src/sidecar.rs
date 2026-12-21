// Sidecar supervision for the bundled `ulg` binary (externalBin "binaries/ulg").
// MIT (c) Gaurav Kumar Yadav, urmate.tech
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use tauri_plugin_shell::process::CommandChild;
use tauri_plugin_shell::ShellExt;

pub struct SidecarHandle {
    child: Option<CommandChild>,
}

impl Drop for SidecarHandle {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            let _ = child.kill();
        }
    }
}

/// True if something already answers /healthz on 127.0.0.1:20200.
/// Deliberately dependency-free (raw HTTP/1.0) to keep the shell small.
pub async fn is_healthy() -> bool {
    tauri::async_runtime::spawn_blocking(|| {
        let addr = "127.0.0.1:20200".parse().unwrap();
        let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else {
            return false;
        };
        let _ = s.set_read_timeout(Some(Duration::from_millis(400)));
        if s.write_all(b"GET /healthz HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").is_err() {
            return false;
        }
        let mut buf = String::new();
        let _ = s.read_to_string(&mut buf);
        buf.contains("200")
    })
    .await
    .unwrap_or(false)
}

pub fn start(app: &tauri::AppHandle) -> Result<SidecarHandle, String> {
    let (_rx, child) = app
        .shell()
        .sidecar("ulg")
        .map_err(|e| e.to_string())?
        .args(["start", "--port", "20200"])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(SidecarHandle { child: Some(child) })
}
