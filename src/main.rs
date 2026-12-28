mod access;
mod api;
mod control;
mod device;
mod discovery;
mod gateway;
mod home;
mod https;
mod settings;
mod store;
mod ui;
mod web;

use std::{
    env,
    ffi::OsString,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use tokio::signal::unix::{SignalKind, signal};

use crate::{control::Control, home::Home, store::Store};

const HELP: &str = "\
homebeat [--port PORT] [FOLDER]

FOLDER       where its data is, the current folder by default
--port PORT  the http port of this run, instead of that of the settings";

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

#[derive(Debug, PartialEq)]
struct Arguments {
    port: Option<u16>,
    folder: PathBuf,
}

impl Arguments {
    fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut arguments = arguments.into_iter();
        let (mut port, mut folder) = (None, None);
        while let Some(argument) = arguments.next() {
            if argument == "--port" {
                let given = arguments
                    .next()
                    .and_then(|given| given.to_str()?.parse().ok());
                port = Some(
                    given
                        .filter(|port| *port != 0)
                        .ok_or("--port: not a port")?,
                );
            } else if argument.to_string_lossy().starts_with('-') || folder.is_some() {
                return Err(HELP.to_owned());
            } else {
                folder = Some(PathBuf::from(argument));
            }
        }
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        if !folder.is_dir() {
            let folder = folder.display();
            return Err(format!(
                "{folder}: not a folder, where the data would be\n\n{HELP}"
            ));
        }
        Ok(Self { port, folder })
    }
}

/// Until what it returns is dropped: two of them would each write their own settings.
fn alone_in(folder: &Path) -> Result<File, String> {
    let error = |error: &dyn std::fmt::Display| format!("{}: {error}", folder.display());
    let held = File::open(folder).map_err(|cause| error(&cause))?;
    match held.try_lock() {
        Ok(()) => Ok(held),
        Err(TryLockError::WouldBlock) => Err(error(&"homebeat already runs with this folder")),
        Err(TryLockError::Error(cause)) => Err(error(&cause)),
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = Arguments::parse(env::args_os().skip(1))?;
    let _alone = alone_in(&arguments.folder)?;
    let database = arguments.folder.join("homebeat.db");
    let old = arguments.folder.join("homebeat.toml");
    if old.exists() {
        eprintln!(
            "{} is not read: everything is set in the settings page. The devices are in {}: \
             if that file named another database, move it there",
            old.display(),
            database.display()
        );
    }
    let home = Arc::new(Home::new(Store::open(&database)?)?);

    let mut terminate = signal(SignalKind::terminate())?;
    let port = arguments.port.unwrap_or(home.settings().http_port);
    let listener = control::listen(port).map_err(|error| {
        format!("cannot listen on port {port}: {error}\n`homebeat --port PORT` uses another one")
    })?;
    tokio::spawn(discovery::run(home.clone()));

    let (control, changes) = Control::new(home.clone(), arguments.port);
    let app = web::router(control);
    tokio::spawn(gateway::follow(changes.https.clone(), home.clone()));
    let https = https::file(&database);
    let https = https::follow(changes.https, https, home.clone(), app.clone());
    let https = tokio::spawn(https);
    tokio::spawn({
        let home = home.clone();
        async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            home.close();
        }
    });
    control::serve_http(listener, changes.http, home.clone(), app).await?;
    if let Err(error) = https.await {
        eprintln!("https: {error}");
    }
    home.save_seen();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Arguments, String> {
        Arguments::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn the_folder_and_the_port_are_optional() {
        for (arguments, port, folder) in [
            (&[][..], None, "."),
            (&["src"], None, "src"),
            (&["--port", "81"], Some(81), "."),
            (&["src", "--port", "81"], Some(81), "src"),
        ] {
            let folder = folder.into();
            assert_eq!(parse(arguments), Ok(Arguments { port, folder }));
        }
    }

    #[test]
    fn a_folder_is_for_one_homebeat_at_a_time() {
        let folder = tempfile::tempdir().unwrap();
        let first = alone_in(folder.path()).unwrap();
        let second = alone_in(folder.path()).unwrap_err();
        assert!(second.contains("already runs"), "{second}");
        drop(first);
        alone_in(folder.path()).unwrap();
    }

    #[test]
    fn what_is_not_understood_is_told() {
        for (arguments, told) in [
            (&["--port"][..], "--port"),
            (&["--port", "0"], "--port"),
            (&["--port", "http"], "--port"),
            (&["--help"], "FOLDER"),
            (&["src", "ui"], "FOLDER"),
            (&["Cargo.toml"], "Cargo.toml: not a folder"),
            (&["nowhere"], "nowhere: not a folder"),
        ] {
            let error = parse(arguments).unwrap_err();
            assert!(error.contains(told), "{error}");
        }
    }
}
