use lw_rpc::{Fault, Request, Response, call, home};
use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let request = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["status"] => Request::Health,
        ["doctor", "--verify-ledger"] => Request::Ledger,
        _ => {
            eprintln!("usage: lw status | lw doctor --verify-ledger");
            return ExitCode::from(2);
        }
    };
    match run(request).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(3),
        Err(e) => {
            eprintln!("lw: {e}");
            ExitCode::FAILURE
        }
    }
}
async fn run(request: Request) -> Result<bool, Fault> {
    let root = home()?;
    let response = call(&root, request).await?;
    if request == Request::Health {
        let vault = call(&root, Request::Vault).await?;
        println!("{}", serde_json::json!([response, vault]));
    } else {
        println!("{}", serde_json::json!(response));
    }
    Ok(!matches!(response,Response::Ledger(v) if v.first_invalid.is_some()))
}
