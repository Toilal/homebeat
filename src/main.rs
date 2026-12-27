mod api;
mod config;
mod device;
mod discovery;
mod home;
mod store;
mod ui;
mod web;

use std::{env, path::PathBuf, process::ExitCode, sync::Arc};

use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};

use crate::{config::Config, home::Home, store::Store};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("homebeat.toml"), PathBuf::from);
    let config = Config::load(&path)?;
    let home = Arc::new(Home::new(Store::open(&config.database)?)?);

    let mut terminate = signal(SignalKind::terminate())?;
    let listener = TcpListener::bind(config.listen).await?;
    println!("listening on http://{}", listener.local_addr()?);
    tokio::spawn(discovery::run(home.clone()));

    axum::serve(listener, web::router(home.clone()))
        .with_graceful_shutdown({
            let home = home.clone();
            async move {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
                home.close();
            }
        })
        .await?;
    home.save_seen();
    Ok(())
}
