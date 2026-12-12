use lw_rpc::{self as rpc, Fault, Health, LedgerStatus, Request, Response, VaultStatus};
use specta_typescript::Typescript;
use tauri_specta::{Builder, collect_commands};

#[tauri::command]
async fn health() -> Result<Health, Fault> {
    match rpc::call(&rpc::home()?, Request::Health).await? {
        Response::Health(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn vault() -> Result<VaultStatus, Fault> {
    match rpc::call(&rpc::home()?, Request::Vault).await? {
        Response::Vault(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
#[tauri::command]
async fn ledger() -> Result<LedgerStatus, Fault> {
    match rpc::call(&rpc::home()?, Request::Ledger).await? {
        Response::Ledger(v) => Ok(v),
        _ => Err(Fault::Protocol),
    }
}
fn commands() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new().commands(collect_commands![health, vault, ledger])
}
const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../apps/web/src/bindings.ts");
fn main() {
    let builder = commands();
    if std::env::args().nth(1).as_deref() == Some("--export-bindings") {
        builder
            .export(Typescript::default(), BINDINGS)
            .expect("export bindings");
        return;
    }
    tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .run(tauri::generate_context!())
        .expect("desktop startup");
}
#[test]
fn typescript_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bindings.ts");
    commands().export(Typescript::default(), &out).unwrap();
    assert_eq!(
        std::fs::read_to_string(out).unwrap(),
        std::fs::read_to_string(BINDINGS).unwrap()
    );
}
