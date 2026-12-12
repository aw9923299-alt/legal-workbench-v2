//! Plist management only. Never invokes launchctl.
use plist::{Dictionary, Value};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};
const LABEL: &str = "local.legal-workbench.v2";
pub fn manage(args: &[String]) -> io::Result<()> {
    let usage =
        || io::Error::other("render-launchd | install-agent | uninstall-agent [--output-dir DIR]");
    let (action, rest) = args.split_first().ok_or_else(usage)?;
    let dir = match rest {
        [] => None,
        [key, val] if key == "--output-dir" && !val.is_empty() => Some(PathBuf::from(val)),
        _ => return Err(usage()),
    };
    let base = std::env::current_exe()?
        .parent()
        .ok_or_else(usage)?
        .to_path_buf();
    let app = base.join("LWEngine.app/Contents/MacOS/lw-daemon");
    let program = if app.is_file() {
        app
    } else {
        base.join("lw-daemon")
    };
    let mut data = Dictionary::new();
    data.insert("Label".into(), Value::String(LABEL.into()));
    data.insert(
        "ProgramArguments".into(),
        Value::Array(vec![
            Value::String(program.to_str().ok_or_else(usage)?.into()),
            Value::String("--native".into()),
        ]),
    );
    data.insert("RunAtLoad".into(), Value::Boolean(true));
    data.insert("KeepAlive".into(), Value::Boolean(true));
    data.insert("ThrottleInterval".into(), Value::Integer(15.into()));
    data.insert(
        "LimitLoadToSessionType".into(),
        Value::String("Aqua".into()),
    );
    let doc = Value::Dictionary(data);
    let mut bytes = vec![];
    doc.to_writer_xml(&mut bytes).map_err(io::Error::other)?;
    if Value::from_reader_xml(bytes.as_slice()).map_err(io::Error::other)? != doc {
        return Err(usage());
    }
    if action == "render-launchd" && dir.is_none() {
        return io::stdout().write_all(&bytes);
    }
    let dir = match dir {
        Some(d) => d,
        None => {
            PathBuf::from(std::env::var_os("HOME").ok_or_else(usage)?).join("Library/LaunchAgents")
        }
    };
    let path = dir.join(format!("{LABEL}.plist"));
    match action.as_str() {
        "uninstall-agent" => {
            if !path.symlink_metadata()?.is_file()
                || Value::from_file(&path).map_err(io::Error::other)? != doc
            {
                return Err(io::Error::other(
                    "refusing to remove a different definition",
                ));
            }
            fs::remove_file(&path)?;
        }
        "render-launchd" | "install-agent" => {
            if action == "install-agent" && !program.is_file() {
                return Err(io::Error::other("missing daemon"));
            }
            fs::create_dir_all(&dir)?;
            if path.exists() && path.symlink_metadata()?.is_file() && fs::read(&path)? == bytes {
                return Ok(());
            }
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        _ => return Err(usage()),
    }
    println!("{}", path.display());
    Ok(())
}
