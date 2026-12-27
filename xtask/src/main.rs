use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode},
    thread,
    time::{Duration, SystemTime},
};

const HELP: &str = "\
The development tools of homebeat

cargo x dev [api|ui]         run the API and the UI, or one of them
cargo x build [ui|pi|local]  build the UI then the Pi binary, or one of them;
                             local: the UI then a release for this machine
cargo x check [rust|ui]      run every check to pass before a commit, or one side
cargo x generate             update the API schema and the UI's client";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] | ["help" | "-h" | "--help"] => {
            println!("{HELP}");
            Ok(())
        }
        ["dev"] => dev(true, true),
        ["dev", "api"] => dev(true, false),
        ["dev", "ui"] => dev(false, true),
        ["build"] => build_ui().and_then(|()| cargo(&["pi"])),
        ["build", "ui"] => build_ui(),
        ["build", "pi"] => cargo(&["pi"]),
        ["build", "local"] => build_ui().and_then(|()| cargo(&["build", "--release"])),
        ["check"] => check_rust().and_then(|()| check_ui()),
        ["check", "rust"] => check_rust(),
        ["check", "ui"] => check_ui(),
        ["generate"] => generate(),
        _ => Err(format!("unknown command: {}\n\n{HELP}", args.join(" "))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Runs until Ctrl+C, which the terminal sends to the children too, or until one stops.
fn dev(api: bool, ui: bool) -> Result {
    // Children are started without cargo or npm in between: killing those leaves theirs running.
    let mut commands = Vec::new();
    if api {
        cargo(&["build"])?;
        let xtask = env::current_exe().map_err(|error| error.to_string())?;
        commands.push(in_dir(&root(), xtask.with_file_name("homebeat")));
    }
    if ui {
        npm(&["run", "generate"])?;
        commands.push(in_dir(&ui_dir(), ui_dir().join("node_modules/.bin/vite")));
    }

    let mut children: Vec<(String, Child)> = Vec::new();
    let result = commands
        .into_iter()
        .try_for_each(|mut command| {
            let name = name(&command);
            let child = command
                .spawn()
                .map_err(|error| format!("{name}: {error}"))?;
            children.push((name, child));
            Ok(())
        })
        .and_then(|()| wait_for_one(&mut children));
    for (_, child) in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn wait_for_one(children: &mut [(String, Child)]) -> Result {
    loop {
        for (name, child) in &mut *children {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                return Err(format!("{name} stopped: {status}"));
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn build_ui() -> Result {
    npm(&["run", "build"])
}

fn check_rust() -> Result {
    cargo(&["fmt", "--all", "--check"])?;
    cargo(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ])?;
    cargo(&["test", "--workspace"])
}

fn check_ui() -> Result {
    build_ui()?;
    npm(&["test"])
}

fn generate() -> Result {
    run(in_dir(&root(), "cargo")
        .args(["test", "the_committed_schema_is_current"])
        .env("UPDATE_OPENAPI", "1"))?;
    npm(&["run", "generate"])
}

fn cargo(args: &[&str]) -> Result {
    run(in_dir(&root(), "cargo").args(args))
}

/// Installs the packages first when the lock file is newer than what is installed.
fn npm(args: &[&str]) -> Result {
    let installed = modified(&ui_dir().join("node_modules/.package-lock.json"));
    if installed.is_none() || installed < modified(&ui_dir().join("package-lock.json")) {
        run(in_dir(&ui_dir(), "npm").arg("ci"))?;
    }
    run(in_dir(&ui_dir(), "npm").args(args))
}

fn run(command: &mut Command) -> Result {
    let name = name(command);
    eprintln!("\n> {name}");
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{name}: {status}")),
        Err(error) => Err(format!("{name}: {error}")),
    }
}

fn name(command: &Command) -> String {
    let program = Path::new(command.get_program()).file_name();
    program
        .into_iter()
        .chain(command.get_args())
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

fn in_dir(dir: &Path, program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.current_dir(dir);
    command
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|file| file.modified()).ok()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn ui_dir() -> PathBuf {
    root().join("ui")
}
