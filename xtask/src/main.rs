use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode},
    thread,
    time::{Duration, SystemTime},
};

const HELP: &str = "\
The development tools of homebeat

cargo x dev [api|ui]         run the API and the UI, or one of them, and follow changes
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

/// Runs until Ctrl+C, which the terminal sends to the children too, or until Vite stops.
///
/// Children are started without cargo or npm in between: killing those leaves theirs running.
fn dev(api: bool, ui: bool) -> Result {
    let mut sources = sources();
    if api {
        cargo(&["build"])?;
        update_schema()?;
    }
    if ui {
        npm(&["run", "generate"])?;
    }
    let mut server = api.then(start_api).transpose()?;
    let mut vite = ui
        .then(|| Running::start(in_dir(&ui_dir(), ui_dir().join("node_modules/.bin/vite"))))
        .transpose()?;

    loop {
        thread::sleep(Duration::from_millis(300));
        if let Some(stopped) = vite.as_mut().and_then(Running::stopped) {
            return Err(stopped);
        }
        if let Some(stopped) = server.as_mut().and_then(Running::stopped) {
            eprintln!("\n{stopped}, waiting for a change");
            server = None;
        }
        if api && sources != self::sources() {
            sources = settled_sources();
            match cargo(&["build"]) {
                Ok(()) => {
                    // The port has to be free before the new one starts.
                    drop(server.take());
                    server = Some(start_api()?);
                    if let Err(message) = refresh_client(ui) {
                        eprintln!("{message}");
                    }
                }
                Err(message) => eprintln!("{message}, waiting for a change"),
            }
        }
    }
}

fn start_api() -> Result<Running> {
    let xtask = env::current_exe().map_err(|error| error.to_string())?;
    let mut homebeat = in_dir(&root(), xtask.with_file_name("homebeat"));
    // Where Vite looks for the API, whatever the settings say.
    homebeat.args(["--port", "8080"]);
    Running::start(homebeat)
}

/// Vite reloads the page by itself when the client changes.
fn refresh_client(ui: bool) -> Result {
    let schema = || fs::read(ui_dir().join("openapi.json")).ok();
    let before = schema();
    update_schema()?;
    if ui && schema() != before {
        npm(&["run", "generate"])?;
    }
    Ok(())
}

/// A child process, stopped when dropped.
struct Running {
    name: String,
    child: Child,
}

impl Running {
    fn start(mut command: Command) -> Result<Self> {
        let name = name(&command);
        match command.spawn() {
            Ok(child) => Ok(Self { name, child }),
            Err(error) => Err(format!("{name}: {error}")),
        }
    }

    fn stopped(&mut self) -> Option<String> {
        let status = self.child.try_wait().ok().flatten()?;
        Some(format!("{} stopped: {status}", self.name))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Asked first, so that homebeat closes its connections: the UI then connects again.
        let pid = self.child.id().to_string();
        let _ = Command::new("kill").arg(pid).status();
        for _ in 0..20 {
            if self.stopped().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Sources = Vec<(PathBuf, Option<SystemTime>)>;

/// What the API is built from, each with its last change.
fn sources() -> Sources {
    let mut found = Vec::new();
    for file in ["Cargo.toml", "Cargo.lock", "build.rs"] {
        let path = root().join(file);
        found.push((path.clone(), modified(&path)));
    }
    let mut folders = vec![root().join("src")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push((path.clone(), modified(&path)));
            }
        }
    }
    found.sort();
    found
}

/// Waits for the end of a series of changes, as a branch switch makes.
fn settled_sources() -> Sources {
    let mut last = sources();
    loop {
        thread::sleep(Duration::from_millis(200));
        let now = sources();
        if now == last {
            return now;
        }
        last = now;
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
    update_schema()?;
    npm(&["run", "generate"])
}

fn update_schema() -> Result {
    run(in_dir(&root(), "cargo")
        .args(["test", "--quiet", "the_committed_schema_is_current"])
        .env("UPDATE_OPENAPI", "1"))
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
