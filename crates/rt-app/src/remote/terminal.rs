//! `remotarium-cli`: starts the program without a window, and asks a running one.
use super::{
    commands::{Code, Reply, Request, Status, TaskLine, TransferLine},
    control::Line,
    server::{Handle, Options, Server},
    service,
};
use crate::{
    desktop::instance::{Claim, claim_within},
    format,
    state::sentence,
};
use clap::{CommandFactory, Parser, Subcommand};
use rt_core::{jobs::JobId, link::PORT, paths};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

#[derive(Parser)]
#[command(
    name = "remotarium-cli",
    version,
    about = "Remotarium without a window, for servers",
    after_help = "Set it up from the Remotarium app on another computer: choose \"Connect to \
                  another Remotarium…\" there, and type the code that --pair shows."
)]
struct Cli {
    #[command(subcommand)]
    what: Option<What>,
    /// Show a code that lets one more device in. Starts Remotarium if it does not run
    #[arg(long, global = true)]
    pair: bool,
    /// With --pair: shut out all devices that were paired before, such as a lost one
    #[arg(long, global = true, requires = "pair")]
    forget_others: bool,
    /// The folder with its settings
    #[arg(long, global = true, value_name = "FOLDER")]
    data: Option<PathBuf>,
    /// Answer as JSON, for scripts
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum What {
    /// Run in this terminal until Ctrl+C
    Run(Run),
    /// Run always, from the start of the computer
    Service {
        #[command(subcommand)]
        what: Service,
    },
    /// What goes on
    Status,
    /// Saved tasks
    Tasks {
        #[command(subcommand)]
        what: Option<Task>,
    },
    /// What is copied, moved and synced
    Transfers {
        #[command(subcommand)]
        what: Option<Transfer>,
    },
    /// Start no more transfers
    Pause,
    /// Start transfers again
    Resume,
    /// Storage that is mounted as a drive or folder
    Mounts {
        #[command(subcommand)]
        what: Option<Mount>,
    },
    /// Devices that may connect
    Devices {
        #[command(subcommand)]
        what: Option<Device>,
    },
    /// The latest messages
    Log,
}

#[derive(clap::Args, Clone)]
pub(super) struct Run {
    /// The UDP port for other devices
    #[arg(long, default_value_t = PORT)]
    pub port: u16,
    /// Do not tell the network that this computer is here
    #[arg(long)]
    pub no_announce: bool,
    /// Where storage is mounted, for all who may open this folder
    #[arg(long, value_name = "FOLDER")]
    pub mounts: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Service {
    /// Install, start and show a code for the first device
    Install(service::Install),
    /// Stop and remove. Settings and tasks stay
    Uninstall,
    /// Whether it is installed and runs
    Status,
    /// How the system starts it
    #[command(hide = true)]
    Start(Run),
}

#[derive(Subcommand)]
enum Task {
    /// Start one now
    Run { name: String },
}
#[derive(Subcommand)]
enum Transfer {
    /// Stop one
    Stop { id: JobId },
}
#[derive(Subcommand)]
enum Mount {
    /// Mount a saved one
    On { name: String },
    /// Unmount once everything is uploaded
    Off {
        name: String,
        /// Do not wait for uploads
        #[arg(long)]
        now: bool,
    },
}
#[derive(Subcommand)]
enum Device {
    /// Shut one out
    Remove { name: String },
}

type Done = Result<(), String>;

pub fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match go(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if json => {
            print(&json!({ "error": sentence(&e) }).to_string());
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{}", sentence(&e));
            ExitCode::FAILURE
        }
    }
}

/// `println` would panic when the reader has gone, as with `| head`.
fn print(text: &str) {
    let _ = writeln!(io::stdout(), "{text}");
}

fn go(cli: Cli) -> Done {
    let Cli {
        what,
        pair,
        forget_others: forget,
        data,
        json,
    } = cli;
    // Whoever starts it later may be in another folder.
    let data = data.map(std::path::absolute).transpose();
    let data = data.map_err(|e| e.to_string())?;
    let request = match what {
        Some(What::Run(_)) if json => {
            return Err("--json is for answers, and `run` has none".into());
        }
        Some(What::Run(run)) => return self::run(folder(data)?, &run, pair, forget),
        Some(_) if pair => return Err("--pair goes only with `run`, or alone".into()),
        None if pair => return self::pair(data, forget, json),
        None => {
            let _ = Cli::command().print_help();
            return Ok(());
        }
        Some(What::Service { what }) => {
            let service = paths::service();
            // One place, so that every later command finds it.
            if data.is_some_and(|d| d != service) {
                let service = service.display();
                return Err(format!(
                    "the service keeps everything in {service}. --data goes with `run`"
                ));
            }
            return match what {
                Service::Install(how) => {
                    service::install(&service, &how)?;
                    eprintln!("Remotarium runs now, and starts with this computer.");
                    eprintln!("It keeps everything in {}\n", service.display());
                    show(first_code(&service)?, json)
                }
                Service::Uninstall => {
                    service::uninstall()?;
                    let text = "Remotarium is no longer a service. Its settings and tasks are \
                                still in";
                    show(Reply::Done(format!("{text} {}", service.display())), json)
                }
                Service::Status => show(Reply::Done(service::status()?), json),
                Service::Start(how) => service::start(service, &how),
            };
        }
        Some(What::Status) => Request::Status,
        Some(What::Tasks { what: None }) => Request::Tasks,
        Some(What::Tasks {
            what: Some(Task::Run { name }),
        }) => {
            let there = io::stdin().is_terminal() && io::stdout().is_terminal();
            let alone = json || !there;
            Request::Run { name, alone }
        }
        Some(What::Transfers { what: None }) => Request::Transfers,
        Some(What::Transfers {
            what: Some(Transfer::Stop { id }),
        }) => Request::Stop(id),
        Some(What::Pause) => Request::Pause(true),
        Some(What::Resume) => Request::Pause(false),
        Some(What::Mounts { what: None }) => Request::Mounts,
        Some(What::Mounts {
            what: Some(Mount::On { name }),
        }) => Request::Mount {
            name,
            on: true,
            now: false,
        },
        Some(What::Mounts {
            what: Some(Mount::Off { name, now }),
        }) => Request::Mount {
            name,
            on: false,
            now,
        },
        Some(What::Devices { what: None }) => Request::Devices,
        Some(What::Devices {
            what: Some(Device::Remove { name }),
        }) => Request::RemoveDevice(name),
        Some(What::Log) => Request::Log,
    };
    let line = find(data)?.ok_or(
        "Remotarium does not run on this computer. Start it with `remotarium-cli service \
         install`, or with `remotarium-cli run`",
    )?;
    let mut reply = ask(&line, &request)?;
    if let Reply::Ask { lines, name } = &reply {
        for l in lines {
            print(l);
        }
        let Some(typed) = agreed(name.as_deref()) else {
            return Err("nothing was changed".into());
        };
        reply = ask(&line, &Request::Yes { typed })?;
    }
    show(reply, json)
}

/// What the person typed, if it is a yes.
fn agreed(name: Option<&str>) -> Option<String> {
    let question = match name {
        Some(n) => format!("Type {n} to go on: "),
        None => "Go on? [y/N] ".into(),
    };
    print!("{question}");
    let _ = io::stdout().flush();
    let mut typed = String::new();
    io::stdin().read_line(&mut typed).ok()?;
    let typed = typed.trim();
    let yes = match name {
        Some(n) => typed == n,
        None => ["y", "yes"].contains(&typed.to_lowercase().as_str()),
    };
    yes.then(|| typed.to_owned())
}

/// Where a person's own one keeps its settings.
fn folder(data: Option<PathBuf>) -> Result<PathBuf, String> {
    let own = || std::env::var_os("REMOTARIUM_DATA").map(PathBuf::from);
    let data = data.or_else(own).or_else(paths::server);
    data.ok_or_else(|| "this user has no data folder. Choose one with --data".into())
}

/// The running program: the service, or one that this user started.
fn find(data: Option<PathBuf>) -> Result<Option<Line>, String> {
    let given = data.or_else(|| std::env::var_os("REMOTARIUM_DATA").map(PathBuf::from));
    let all = match given {
        Some(one) => vec![one],
        None => [Some(paths::service()), paths::server()]
            .into_iter()
            .flatten()
            .collect(),
    };
    let mut closed = false;
    for data in all {
        match Line::open(&data) {
            Ok(line) => return Ok(Some(line)),
            Err(e) => closed |= e.kind() == io::ErrorKind::PermissionDenied,
        }
    }
    // A folder that is left of a removed one is closed as well.
    match closed && service::is_installed() {
        true => Err(match cfg!(windows) {
            true => "Remotarium is a service here. Use a terminal that runs as administrator",
            false => "Remotarium is a service here. Use sudo",
        }
        .into()),
        false => Ok(None),
    }
}

/// Asks a service that was just started. It needs a moment, and may end again at once.
fn first_code(data: &Path) -> Result<Reply, String> {
    let forget = false;
    for _ in 0..150 {
        let asked = Line::open(data).and_then(|l| l.ask(&Request::Pair { forget }));
        match asked {
            Ok(Reply::Error(e)) => return Err(e),
            Ok(reply) => return Ok(reply),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let log = std::fs::read_to_string(data.join(service::LOG)).unwrap_or_default();
    let why = log
        .lines()
        .last()
        .unwrap_or(match cfg!(target_os = "linux") {
            true => "it does not answer. See why with `journalctl -u remotarium`",
            false => "it does not answer",
        });
    Err(format!("the service was installed, but {why}"))
}

fn ask(line: &Line, request: &Request) -> Result<Reply, String> {
    match line.ask(request) {
        Ok(Reply::Error(e)) => Err(e),
        Ok(reply) => Ok(reply),
        Err(e) => Err(format!("Remotarium did not answer: {e}")),
    }
}

fn pair(data: Option<PathBuf>, forget: bool, json: bool) -> Done {
    if let Some(line) = find(data.clone())? {
        return show(ask(&line, &Request::Pair { forget })?, json);
    }
    if json {
        return Err("Remotarium does not run. --json is for answers of one that does".into());
    }
    if data.is_none() && service::is_installed() {
        return Err("the Remotarium service is stopped. Start it first".into());
    }
    let run = Run {
        port: PORT,
        no_announce: false,
        mounts: None,
    };
    self::run(folder(data)?, &run, true, forget)
}

/// Goes on until the person or the system ends it.
fn run(data: PathBuf, how: &Run, pair: bool, forget: bool) -> Done {
    let server = open(&data, how)?;
    let handle = server.handle();
    let host = handle.host.clone();
    let at = host.address().unwrap_or_else(|| "no network yet".into());
    print(&format!(
        "Remotarium runs on {} ({at}). Ctrl+C ends it.\n",
        host.name()
    ));
    if forget {
        host.forget(|_| true).map_err(|e| e.to_string())?;
    }
    // Nobody reads it in the log of a service, and it would replace the one that is asked for.
    if pair || host.devices().is_empty() && io::stdout().is_terminal() {
        let code = host.let_in().map_err(|e| e.to_string())?;
        show_code(&Code {
            code,
            name: host.name().into(),
            address: host.address(),
        });
    }
    stop_on_signal(handle);
    server.run();
    Ok(())
}

pub(super) fn open(data: &Path, how: &Run) -> Result<Server, String> {
    make_private(data).map_err(|e| format!("{} can't be used: {e}", data.display()))?;
    let instance = match claim_within(data, Duration::from_secs(5)) {
        Ok(Claim::First(i)) => i,
        Ok(Claim::Second { .. }) => return Err("Remotarium runs already".into()),
        Err(e) => return Err(format!("{} can't be used: {e}", data.display())),
    };
    let options = Options {
        data: data.into(),
        port: how.port,
        announce: !how.no_announce,
        mounts: how.mounts.clone(),
    };
    Server::start(options, Some(instance)).map_err(|e| e.to_string())
}

/// Tokens and passwords are in there.
fn make_private(data: &Path) -> io::Result<()> {
    if data.is_dir() {
        return Ok(());
    }
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(data)?;
    #[cfg(windows)]
    service::close_to_others(data).map_err(io::Error::other)?;
    Ok(())
}

/// Lets go of drives and rclone when the person or the system asks for the end.
pub(super) fn stop_on_signal(handle: Handle) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let Ok(runtime) = runtime else { return };
        runtime.block_on(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                let mut term = signal(SignalKind::terminate()).expect("a usual signal");
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
        });
        handle.stop();
    });
}

fn show(reply: Reply, json: bool) -> Done {
    if json {
        let value = match &reply {
            Reply::Done(text) => json!({ "done": text }),
            // Without the name of the kind around it.
            other => match serde_json::to_value(other).map_err(|e| e.to_string())? {
                Value::Object(o) => o.into_iter().next().map(|(_, v)| v).unwrap_or_default(),
                v => v,
            },
        };
        let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
        print(&text);
        return Ok(());
    }
    match reply {
        Reply::Error(e) => return Err(e),
        Reply::Ask { .. } => return Err("another question came up. Try again".into()),
        Reply::Done(text) => print(&text),
        Reply::Code(code) => show_code(&code),
        Reply::Status(s) => show_status(&s),
        Reply::Devices(all) => {
            let row = |d: super::commands::Device| {
                let at = d.last_address.unwrap_or_default();
                vec![d.name, format::date_time(d.paired_at), at]
            };
            let none = "No device is paired yet. `remotarium-cli --pair` shows a code.";
            table(
                ["NAME", "PAIRED", "LAST ADDRESS"],
                all.into_iter().map(row),
                none,
            );
        }
        Reply::Tasks(all) => {
            let head = ["NAME", "STATE", "LAST RUN", "NEXT RUN", "WHAT"];
            let none = "No tasks yet. Make them in the app that is paired with this computer.";
            table(head, all.into_iter().map(task_row), none);
        }
        Reply::Transfers(all) => {
            if all.paused {
                print("Paused. `remotarium-cli resume` goes on.\n");
            }
            let head = ["ID", "STATE", "WHAT", "TO", ""];
            let none = "Nothing was transferred yet.";
            table(head, all.transfers.into_iter().map(transfer_row), none);
        }
        Reply::Mounts(all) => {
            let row = |m: super::commands::MountLine| {
                let more = match (m.error, m.waiting_uploads) {
                    (Some(e), _) => sentence(&e),
                    (_, Some(n)) if n > 0 => {
                        format!("{} to upload", format::count(n as usize, "file"))
                    }
                    _ => String::new(),
                };
                vec![m.name, m.state, m.at.unwrap_or_default(), more]
            };
            let none = "Nothing is set up to be mounted. Do that in the paired app.";
            table(["NAME", "STATE", "AT", ""], all.into_iter().map(row), none);
        }
        Reply::Log(all) => {
            for l in &all {
                let sign = if l.bad { "!" } else { " " };
                print(&format!("{} {sign} {}", format::date_time(l.at), l.text));
            }
            if all.is_empty() {
                print("No messages since the start.");
            }
        }
    }
    Ok(())
}

fn show_code(c: &Code) {
    print("To open this Remotarium on another computer:\n");
    print("  1. Start Remotarium there and choose \"Connect to another Remotarium…\"");
    print("     in the menu with your remotes, or search for it with Ctrl+K.");
    match &c.address {
        Some(a) => print(&format!("  2. Choose {}, or type {a}", c.name)),
        None => print(&format!("  2. Choose {}", c.name)),
    }
    print(&format!("  3. Type this code: {}\n", c.code));
    print("It works once, for ten minutes. Whoever has it can use everything here.");
}

fn show_status(s: &Status) {
    let at = s.address.as_deref().unwrap_or("no address");
    print(&format!("{} ({at}), Remotarium {}", s.name, s.version));
    print(&format!("rclone:   {}", s.rclone));
    print(&format!("Network:  {}", s.network));
    let devices = format::count(s.paired_devices, "device");
    let viewer = match &s.viewer {
        Some(v) => format!("{devices}, shown on {v} now"),
        None => devices,
    };
    print(&format!("Paired:   {viewer}"));
    let remotes = format::count(s.remotes, "remote");
    print(&format!("Storage:  {remotes}, {} mounted\n", s.mounted));
    for line in &s.news {
        print(line);
    }
}

fn task_row(t: TaskLine) -> Vec<String> {
    let last = match (t.last_run, t.last_result) {
        (Some(at), Some(how)) => format!("{}, {how}", format::date_time(at)),
        _ => "never".into(),
    };
    let next = match t.next_run {
        _ if t.when_files_change => "when files change".into(),
        Some(at) => format::date_time(at),
        None => String::new(),
    };
    vec![
        t.name,
        t.state,
        last,
        next,
        format!("{} to {}", t.what, t.to),
    ]
}

fn transfer_row(t: TransferLine) -> Vec<String> {
    let mut more = vec![];
    more.extend(t.percent.map(|p| format!("{p}%")));
    more.extend(t.bytes_per_second.map(format::speed));
    more.extend(t.seconds_left.map(format::eta));
    more.extend(t.finished_at.map(format::date_time));
    more.extend(t.error.as_deref().map(sentence));
    vec![t.id.to_string(), t.state, t.what, t.to, more.join(", ")]
}

/// Columns as wide as what is in them.
fn table<const N: usize>(head: [&str; N], rows: impl Iterator<Item = Vec<String>>, none: &str) {
    let mut all = vec![head.map(str::to_owned).to_vec()];
    // One line for each, whatever is in a name.
    let plain = |t: String| t.replace(|c: char| c.is_control(), " ");
    all.extend(rows.map(|r| r.into_iter().map(plain).collect()));
    if all.len() == 1 {
        return print(none);
    }
    let wide = |i: usize| all.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let widths: Vec<_> = (0..N).map(wide).collect();
    for row in &all {
        let cells = row.iter().zip(&widths).map(|(t, w)| format!("{t:<w$}"));
        print(cells.collect::<Vec<_>>().join("  ").trim_end());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_understood() {
        Cli::command().debug_assert();
        let ok = |line: &str| Cli::try_parse_from(line.split(' ')).is_ok();
        for line in [
            "x --pair",
            "x --pair --forget-others",
            "x --pair run",
            "x run --pair",
            "x tasks run Photos --json",
            "x transfers stop 3",
            "x mounts off b2:x --now",
            "x service install --user me",
        ] {
            assert!(ok(line), "{line}");
        }
        for line in ["x --forget-others", "x transfers stop a", "x tasks stop"] {
            assert!(!ok(line), "{line}");
        }
    }
}
