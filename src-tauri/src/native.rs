use lw_rpc::Fault;
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

static DROP: Mutex<Option<(PathBuf, Instant)>> = Mutex::new(None);
static PICK: Mutex<Option<(String, PathBuf, Instant)>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(0);

pub fn drop_event(event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event
        && let Ok(mut p) = DROP.lock()
    {
        *p = match paths.as_slice() {
            [file] => Some((file.clone(), Instant::now())),
            _ => None,
        }
    }
}
fn grant(path: PathBuf) -> Result<(String, String), Fault> {
    let token = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::Input)?
        .to_owned();
    *PICK.lock().map_err(|_| Fault::Input)? = Some((token.clone(), path, Instant::now()));
    Ok((token, name))
}
pub fn take(token: &str) -> Result<String, Fault> {
    let (k, p, t) = PICK
        .lock()
        .map_err(|_| Fault::Input)?
        .take()
        .ok_or(Fault::Input)?;
    if token != k || t.elapsed().as_secs() > 120 {
        return Err(Fault::Input);
    }
    p.into_os_string().into_string().map_err(|_| Fault::Input)
}
#[tauri::command]
pub async fn dropped_file() -> Result<Option<(String, String)>, Fault> {
    DROP.lock()
        .map_err(|_| Fault::Input)?
        .take()
        .filter(|(_, t)| t.elapsed().as_secs() < 3)
        .map(|(p, _)| grant(p))
        .transpose()
}
#[tauri::command]
pub async fn choose_file() -> Result<Option<(String, String)>, Fault> {
    let out = tauri::async_runtime::spawn_blocking(|| {
        std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "POSIX path of (choose file with prompt \"选择一份案卷原件\")",
            ])
            .output()
    })
    .await
    .map_err(|_| Fault::Runtime)??;
    if !out.status.success() {
        return if String::from_utf8_lossy(&out.stderr).contains("-128") {
            Ok(None)
        } else {
            Err(Fault::Input)
        };
    }
    grant(PathBuf::from(
        String::from_utf8(out.stdout)
            .map_err(|_| Fault::Input)?
            .trim_end_matches('\n'),
    ))
    .map(Some)
}

static SAVED: Mutex<Option<(String, PathBuf)>> = Mutex::new(None);
#[tauri::command]
pub async fn save_delivery_copy(id: String, name: String) -> Result<Option<String>, Fault> {
    if name.is_empty()
        || name.starts_with('.')
        || name.contains(['/', ':', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(Fault::Input);
    }
    let out=tauri::async_runtime::spawn_blocking(move||std::process::Command::new("/usr/bin/osascript").args(["-e","on run argv","-e","return POSIX path of (choose file name with prompt \"另存独立副本，不覆盖已有文件\" default name (item 1 of argv))","-e","end run","--",&name]).output()).await.map_err(|_|Fault::Runtime)??;
    if !out.status.success() {
        return if String::from_utf8_lossy(&out.stderr).contains("-128") {
            Ok(None)
        } else {
            Err(Fault::Input)
        };
    }
    let path = String::from_utf8(out.stdout)
        .map_err(|_| Fault::Input)?
        .trim_end_matches('\n')
        .to_string();
    let arg = lw_rpc::Work::SaveDeliveryCopy {
        export_id: id.clone(),
        path: path.clone(),
    };
    let lw_rpc::Response::Report(r) =
        lw_rpc::call(&lw_rpc::home()?, lw_rpc::Request::Work(Box::new(arg))).await?
    else {
        return Err(Fault::Protocol);
    };
    let lw_rpc::Report::Id(h) = *r else {
        return Err(Fault::Protocol);
    };
    *SAVED.lock().map_err(|_| Fault::Input)? = Some((id, path.into()));
    Ok(Some(h))
}
#[tauri::command]
pub async fn reveal_copy(id: String) -> Result<(), Fault> {
    let (k, path) = SAVED
        .lock()
        .map_err(|_| Fault::Input)?
        .clone()
        .ok_or(Fault::Input)?;
    if k != id || !path.symlink_metadata()?.is_file() {
        return Err(Fault::Input);
    }
    if std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()?
        .success()
    {
        Ok(())
    } else {
        Err(Fault::Input)
    }
}
