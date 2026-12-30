//! Lets the system run Remotarium always: systemd, launchd or a Windows service.
use super::terminal::Run;
use crate::{pane::Side, state::State};
use std::{
    path::Path,
    process::{Command, Stdio},
};

/// Beside the settings. Says why it did not start, where the system keeps no such notes.
pub const LOG: &str = "service.log";

#[derive(clap::Args)]
pub(super) struct Install {
    /// Run as this user, instead of one that is made for it. Not on Windows
    #[arg(long)]
    pub user: Option<String>,
    /// The UDP port for other devices
    #[arg(long, default_value_t = rt_core::link::PORT)]
    pub port: u16,
    /// Do not tell the network that this computer is here
    #[arg(long)]
    pub no_announce: bool,
}

impl Install {
    /// What the system starts, after the name of the program.
    fn arguments(&self, data: &Path, mounts: Option<&str>) -> Vec<String> {
        let start = if cfg!(windows) {
            vec!["service", "start"]
        } else {
            vec!["run"]
        };
        let mut all: Vec<String> = start.into_iter().map(Into::into).collect();
        all.extend(["--data".into(), data.display().to_string()]);
        all.extend(["--port".into(), self.port.to_string()]);
        if self.no_announce {
            all.push("--no-announce".into());
        }
        if let Some(m) = mounts {
            all.extend(["--mounts".into(), m.into()]);
        }
        all
    }
}

impl State {
    /// What an administrator can type to let the service use a folder that failed with `error`.
    /// `None` if this is not the service.
    pub(crate) fn way_into(&self, side: Side, error: &str) -> Option<String> {
        let error = error.to_lowercase();
        let closed = ["permission denied", "access is denied"];
        let at = self.pane(side).tab().at.as_ref()?;
        let ours = self.is_headless() && self.data == rt_core::paths::service();
        if !ours || !at.is_local() || !closed.iter().any(|c| error.contains(c)) {
            return None;
        }
        system::way_into(at.display().as_ref())
    }
}

/// Runs a tool of the system. Returns what it printed.
fn tool(program: &str, arguments: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program} could not be started: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if out.status.success() {
        return Ok(said);
    }
    let error = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    let error = if error.is_empty() { said } else { error };
    Err(format!("{program} failed: {error}"))
}

/// Everything in it will belong to the service, so it may hold nothing else.
fn is_ours(data: &Path) -> Result<(), String> {
    let Ok(mut all) = std::fs::read_dir(data) else {
        return Ok(());
    };
    if data.join("remotarium.db").is_file() || all.next().is_none() {
        return Ok(());
    }
    let data = data.display();
    Err(format!(
        "{data} already holds other files. Move them away first"
    ))
}

/// Puts this program where all users can start it, but only administrators can change it.
fn place(to: &Path) -> Result<(), String> {
    let from = std::env::current_exe().map_err(|e| e.to_string())?;
    let real = |p: &Path| p.canonicalize().ok();
    if to.exists() && real(&from) == real(to) {
        return Ok(());
    }
    let put = || {
        std::fs::create_dir_all(to.parent().expect("a full path"))?;
        let new = to.with_extension("new");
        std::fs::copy(&from, &new)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
        }
        // Windows does not replace a program that runs, but lets it be renamed.
        let old = to.with_extension("old");
        let _ = std::fs::remove_file(&old);
        let moved = cfg!(windows) && std::fs::rename(to, &old).is_ok();
        let done = std::fs::rename(&new, to);
        if moved && done.is_err() {
            std::fs::rename(&old, to)?;
        }
        let _ = std::fs::remove_file(&old);
        done
    };
    let put: std::io::Result<()> = put();
    put.map_err(|e| format!("{} could not be written: {e}", to.display()))
}

#[cfg(unix)]
mod unix {
    use super::tool;

    pub const PROGRAM: &str = "/usr/local/bin/remotarium-cli";

    pub fn needs_root() -> Result<(), String> {
        match tool("id", &["-u"])?.as_str() {
            "0" => Ok(()),
            _ => Err("this needs sudo".into()),
        }
    }

    /// Names end up in files of the system and in commands.
    pub fn is_name(user: &str) -> Result<(), String> {
        let fine = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        match !user.is_empty() && !user.starts_with('-') && user.chars().all(fine) {
            true => Ok(()),
            false => Err(format!("{user} is not the name of a user")),
        }
    }
}

/// Not for Android and others, which have no such service.
#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use super::{Install, Path, Run, is_ours, place, tool, unix::*};

    const UNIT: &str = "/etc/systemd/system/remotarium.service";
    const USER: &str = "remotarium";
    /// Whoever is in the group of the service can look into it.
    const MOUNTS: &str = "/mnt/remotarium";

    fn has_systemd() -> Result<(), String> {
        match Path::new("/run/systemd/system").exists() {
            true => Ok(()),
            false => Err(
                "this computer has no systemd. Let its own tool for services start \
                          `remotarium-cli run`"
                    .into(),
            ),
        }
    }

    pub fn is_installed() -> bool {
        Path::new(UNIT).exists()
    }

    pub fn install(data: &Path, how: &Install) -> Result<(), String> {
        needs_root()?;
        has_systemd()?;
        is_ours(data)?;
        let user = how.user.as_deref().unwrap_or(USER);
        is_name(user)?;
        let home = data.display().to_string();
        if tool("id", &["-u", user]).is_err() {
            if how.user.is_some() {
                return Err(format!("there is no user {user}"));
            }
            let shell = "/usr/sbin/nologin";
            let options = ["--system", "--user-group", "--home-dir", &home, "--shell"];
            tool("useradd", &[&options[..], &[shell, user]].concat())?;
        }
        let group = tool("id", &["-gn", user])?;
        place(PROGRAM.as_ref())?;
        let owner = format!("{user}:{group}");
        tool(
            "install",
            &["-d", "-m", "0700", "-o", user, "-g", &group, &home],
        )?;
        tool("chown", &["-R", &owner, &home])?;
        // Not what is in it, because something may be mounted there.
        tool(
            "install",
            &["-d", "-m", "0750", "-o", user, "-g", &group, MOUNTS],
        )?;
        allow_others()?;
        let unit = unit(&how.arguments(data, Some(MOUNTS)), user);
        std::fs::write(UNIT, unit).map_err(|e| format!("{UNIT} could not be written: {e}"))?;
        tool("systemctl", &["daemon-reload"])?;
        tool("systemctl", &["enable", "remotarium"])?;
        // Also when an older version runs.
        tool("systemctl", &["restart", "remotarium"])?;
        eprintln!("It runs as the user {user}, who can only open what this user may open.");
        eprintln!("To let it use a folder, as root (setfacl is in the package acl):");
        eprintln!("  setfacl -R -m u:{user}:rwX,d:u:{user}:rwX FOLDER");
        eprintln!("and for each closed folder above it: setfacl -m u:{user}:x FOLDER");
        eprintln!("Mounts are in {MOUNTS}. To let somebody look into them:");
        eprintln!("  sudo usermod -aG {group} NAME");
        firewall(how.port);
        eprintln!();
        Ok(())
    }

    /// Without this, files of a mount are only for the user of the service.
    fn allow_others() -> Result<(), String> {
        const FILE: &str = "/etc/fuse.conf";
        const LINE: &str = "user_allow_other";
        let has = |p: &str| {
            ["/usr/bin/", "/bin/"]
                .iter()
                .any(|d| Path::new(&(d.to_string() + p)).exists())
        };
        if !has("fusermount3") && !has("fusermount") {
            // The file belongs to that package, which would stumble over ours.
            eprintln!("To mount storage, install fuse3, then run this once more.");
            return Ok(());
        }
        let old = std::fs::read_to_string(FILE).unwrap_or_default();
        if old.lines().any(|l| l.trim() == LINE) {
            return Ok(());
        }
        let gap = if old.is_empty() || old.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let new = format!("{old}{gap}{LINE}\n");
        std::fs::write(FILE, new).map_err(|e| format!("{FILE} could not be written: {e}"))
    }

    pub fn way_into(folder: &Path) -> Option<String> {
        let user = std::env::var("USER").ok().filter(|u| is_name(u).is_ok())?;
        Some(opening(&user, folder))
    }

    /// Folders above it have to be passed, too.
    fn opening(user: &str, folder: &Path) -> String {
        use std::os::unix::fs::PermissionsExt;
        let quoted = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', r"'\''"));
        let is_open = |p: &Path| p.metadata().is_ok_and(|m| m.permissions().mode() & 1 == 1);
        let above: Vec<_> = folder.ancestors().skip(1).filter(|p| !is_open(p)).collect();
        let above: Vec<_> = above.into_iter().map(quoted).collect();
        let first = match above.is_empty() {
            true => String::new(),
            false => format!("sudo setfacl -m u:{user}:x {} && ", above.join(" ")),
        };
        let all = format!("u:{user}:rwX,d:u:{user}:rwX");
        format!("{first}sudo setfacl -R -m {all} {}", quoted(folder))
    }

    fn firewall(port: u16) {
        let active = |program: &str, arguments: &[&str], word: &str| {
            tool(program, arguments).is_ok_and(|said| said.lines().any(|l| l.trim() == word))
        };
        if active("ufw", &["status"], "Status: active") {
            eprintln!("Your firewall has to let other devices in:");
            eprintln!("  sudo ufw allow {port}/udp && sudo ufw allow 5353/udp");
        } else if active("firewall-cmd", &["--state"], "running") {
            eprintln!("Your firewall has to let other devices in:");
            eprintln!("  sudo firewall-cmd --permanent --add-port={port}/udp --add-service=mdns");
            eprintln!("  sudo firewall-cmd --reload");
        }
    }

    /// `%` and quotes mean something in these files.
    fn quoted(text: &str) -> String {
        let text = text.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{}\"", text.replace('%', "%%").replace('$', "$$"))
    }

    fn unit(arguments: &[String], user: &str) -> String {
        let arguments: Vec<_> = arguments.iter().map(|a| quoted(a)).collect();
        // Mounts need a program that becomes root for a moment, so that is not forbidden here.
        // Only the server itself is told to end, because it unmounts before it ends rclone.
        format!(
            "[Unit]\n\
             Description=Remotarium\n\
             Wants=network-online.target\n\
             After=network-online.target\n\n\
             [Service]\n\
             ExecStart={PROGRAM} {}\n\
             User={user}\n\
             Restart=on-failure\n\
             RestartSec=5\n\
             KillMode=mixed\n\
             TimeoutStopSec=60\n\n\
             [Install]\n\
             WantedBy=multi-user.target\n",
            arguments.join(" ")
        )
    }

    pub fn uninstall() -> Result<(), String> {
        needs_root()?;
        if !is_installed() {
            return Err("the service is not installed".into());
        }
        tool("systemctl", &["disable", "--now", "remotarium"])?;
        std::fs::remove_file(UNIT).map_err(|e| e.to_string())?;
        tool("systemctl", &["daemon-reload"]).map(drop)
    }

    pub fn status() -> Result<String, String> {
        if !is_installed() {
            return Ok("The service is not installed.".into());
        }
        Ok(match tool("systemctl", &["is-active", "remotarium"]) {
            Ok(_) => "The service runs.".into(),
            Err(_) => "The service is installed, but does not run. See why with \
                       `journalctl -u remotarium`."
                .into(),
        })
    }

    pub fn start(data: std::path::PathBuf, how: &Run) -> Result<(), String> {
        let _ = (data, how);
        Err("systemd starts `remotarium-cli run`".into())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_folder_is_opened_with_those_above_it() {
            let text = super::opening("me", "/nowhere/it's".as_ref());
            let end = r"sudo setfacl -R -m u:me:rwX,d:u:me:rwX '/nowhere/it'\''s'";
            assert_eq!(text, format!("sudo setfacl -m u:me:x '/nowhere' && {end}"));
        }

        #[test]
        fn a_unit_keeps_strange_names_together() {
            let all = ["run", "--data", "/srv/a b%\"c"].map(String::from);
            let unit = super::unit(&all, "me");
            let line = r#"ExecStart=/usr/local/bin/remotarium-cli "run" "--data" "/srv/a b%%\"c""#;
            assert!(unit.lines().any(|l| l == line), "{unit}");
            assert!(unit.lines().any(|l| l == "User=me"));
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{Install, LOG, Path, Run, is_ours, place, tool, unix::*};

    const NAME: &str = "remotarium.server";
    const FILE: &str = "/Library/LaunchDaemons/remotarium.server.plist";

    pub fn is_installed() -> bool {
        Path::new(FILE).exists()
    }

    pub fn install(data: &Path, how: &Install) -> Result<(), String> {
        needs_root()?;
        is_ours(data)?;
        // Not as root, because everything that can be seen in the app would be done as root.
        let user = how.user.clone().or_else(|| std::env::var("SUDO_USER").ok());
        let user = user.filter(|u| u != "root");
        let user = user.ok_or("name the user that it runs as, with --user")?;
        is_name(&user)?;
        let group = tool("id", &["-gn", &user])?;
        let record = format!("/Users/{user}");
        let home = tool("dscl", &[".", "-read", &record, "NFSHomeDirectory"])?;
        let home = home.split_once(' ').map_or("/var/empty", |(_, h)| h.trim());
        place(PROGRAM.as_ref())?;
        let folder = data.display().to_string();
        let owner = format!("{user}:{group}");
        tool(
            "install",
            &["-d", "-m", "0700", "-o", &user, "-g", &group, &folder],
        )?;
        tool("chown", &["-R", &owner, &folder])?;
        end();
        let log = data.join(LOG);
        let _ = std::fs::remove_file(&log);
        let log = log.display().to_string();
        let text = plist(&how.arguments(data, None), &user, home, &log);
        std::fs::write(FILE, text).map_err(|e| format!("{FILE} could not be written: {e}"))?;
        tool("launchctl", &["bootstrap", "system", FILE])?;
        eprintln!("It runs as the user {user}.\n");
        Ok(())
    }

    /// Returns once it is really gone. Before that, nothing with this name can be started.
    fn end() {
        let name = format!("system/{NAME}");
        let _ = tool("launchctl", &["bootout", &name]);
        for _ in 0..130 {
            if tool("launchctl", &["print", &name]).is_err() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    /// It runs as a person, so it may open what they may.
    pub fn way_into(_: &Path) -> Option<String> {
        None
    }

    fn safe(text: &str) -> String {
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        text.replace('>', "&gt;")
    }

    fn plist(arguments: &[String], user: &str, home: &str, log: &str) -> String {
        let all = std::iter::once(PROGRAM).chain(arguments.iter().map(String::as_str));
        let all: Vec<_> = all
            .map(|a| format!("<string>{}</string>", safe(a)))
            .collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{NAME}</string>
<key>ProgramArguments</key><array>{}</array>
<key>UserName</key><string>{user}</string>
<key>EnvironmentVariables</key><dict><key>HOME</key><string>{}</string></dict>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ExitTimeOut</key><integer>60</integer>
<key>StandardErrorPath</key><string>{}</string>
</dict></plist>
"#,
            all.join(""),
            safe(home),
            safe(log)
        )
    }

    pub fn uninstall() -> Result<(), String> {
        needs_root()?;
        if !is_installed() {
            return Err("the service is not installed".into());
        }
        end();
        std::fs::remove_file(FILE).map_err(|e| e.to_string())
    }

    pub fn status() -> Result<String, String> {
        if !is_installed() {
            return Ok("The service is not installed.".into());
        }
        let said = tool("launchctl", &["print", &format!("system/{NAME}")]);
        let runs = said.is_ok_and(|s| s.contains("state = running"));
        Ok(match runs {
            true => "The service runs.".into(),
            false => "The service is installed, but does not run.".into(),
        })
    }

    pub fn start(data: std::path::PathBuf, how: &Run) -> Result<(), String> {
        let _ = (data, how);
        Err("launchd starts `remotarium-cli run`".into())
    }
}

#[cfg(windows)]
mod system {
    use super::{Install, LOG, Path, Run, is_ours, place, tool};
    use crate::remote::terminal::open;
    use std::{
        ffi::OsString,
        path::PathBuf,
        sync::{OnceLock, mpsc::channel},
        time::{Duration, Instant},
    };
    use windows_service::{
        define_windows_service,
        service::{
            Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
            ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
            ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
            ServiceType,
        },
        service_control_handler::{self, ServiceControlHandlerResult},
        service_dispatcher,
        service_manager::{ServiceManager, ServiceManagerAccess},
    };

    const NAME: &str = "Remotarium";
    /// Made by Windows for this service alone. It has no password and few rights.
    const ACCOUNT: &str = r"NT SERVICE\Remotarium";
    const RULE: &str = "Remotarium server";
    /// The numbers of Windows for its own accounts, whose names differ in each language.
    const SYSTEM: &str = "*S-1-5-18";
    const ADMINS: &str = "*S-1-5-32-544";
    const USERS: &str = "*S-1-5-32-545";
    /// For unmounting and the last files.
    const PATIENCE: Duration = Duration::from_secs(60);
    const NOT_FOUND: i32 = 1060;
    const DENIED: i32 = 5;
    const RUNS: i32 = 1056;

    fn plain(e: windows_service::Error) -> String {
        match e {
            windows_service::Error::Winapi(e) if e.raw_os_error() == Some(DENIED) => {
                "this needs a terminal that runs as administrator".into()
            }
            windows_service::Error::Winapi(e) => e.to_string(),
            e => e.to_string(),
        }
    }

    fn find(access: ServiceAccess) -> Result<Option<Service>, String> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT);
        match manager.map_err(plain)?.open_service(NAME, access) {
            Ok(s) => Ok(Some(s)),
            Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(NOT_FOUND) => {
                Ok(None)
            }
            Err(e) => Err(plain(e)),
        }
    }

    pub fn is_installed() -> bool {
        find(ServiceAccess::QUERY_STATUS).is_ok_and(|s| s.is_some())
    }

    /// A program of Windows by its full path. By its name alone, one that lies beside a downloaded
    /// `remotarium-cli` would run as administrator.
    pub fn own(program: &str) -> String {
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{windows}\System32\{program}")
    }

    fn drive() -> String {
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
    }

    fn end(service: &Service) -> Result<(), String> {
        let state = || service.query_status().map(|s| s.current_state);
        if state().map_err(plain)? == ServiceState::Stopped {
            return Ok(());
        }
        let until = Instant::now() + PATIENCE + Duration::from_secs(5);
        while state().map_err(plain)? != ServiceState::Stopped {
            // One that is just starting does not listen yet.
            let _ = service.stop();
            if Instant::now() > until {
                return Err("the service does not end".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    /// Who a file or folder belongs to, as a number of Windows.
    fn owner(of: &Path) -> Result<String, String> {
        let ask = "$ErrorActionPreference = 'Stop'; (Get-Acl -LiteralPath $env:REMOTARIUM_PATH)\
                   .GetOwner([Security.Principal.SecurityIdentifier]).Value";
        let out = std::process::Command::new(own(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", ask])
            .env("REMOTARIUM_PATH", of)
            // That of a newer PowerShell keeps this one from finding its own commands.
            .env_remove("PSModulePath")
            .output()
            .map_err(|e| e.to_string())?;
        let owner = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        match owner.starts_with("S-1-") {
            true => Ok(owner),
            false => {
                let error = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                Err(format!(
                    "Windows does not say who {} belongs to: {error}",
                    of.display()
                ))
            }
        }
    }

    /// Anybody may make a folder with this name before us, and put settings in it that start
    /// programs of their own.
    fn is_safe(path: &Path) -> Result<(), String> {
        let name = path.display();
        let meta = path
            .symlink_metadata()
            .map_err(|e| format!("{name}: {e}"))?;
        if meta.is_symlink() {
            return Err(format!("{name} leads somewhere else. Remove it first"));
        }
        let owner = owner(path)?;
        // Services have numbers of their own.
        let fine = [&SYSTEM[1..], &ADMINS[1..]].contains(&owner.as_str())
            || owner.starts_with("S-1-5-80-");
        match fine {
            true => Ok(()),
            false => Err(format!(
                "{name} was made by somebody who is no administrator. Look into it and remove it \
                 first"
            )),
        }
    }

    /// Makes a folder that only administrators can use, or closes one of ours that is there.
    fn prepare(folder: &Path) -> Result<(), String> {
        let name = folder.display().to_string();
        let bad = |e: std::io::Error| format!("{name} could not be made: {e}");
        let is_new = match std::fs::create_dir(folder) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                is_safe(folder)?;
                false
            }
            Err(e) => return Err(bad(e)),
        };
        let icacls = own("icacls.exe");
        tool(&icacls, &[&name, "/setowner", ADMINS, "/q"])?;
        let all = [SYSTEM, ADMINS].map(|who| format!("{who}:(OI)(CI)F"));
        let mut arguments = vec![name.as_str(), "/inheritance:r", "/grant:r"];
        arguments.extend(all.iter().map(String::as_str));
        arguments.push("/q");
        tool(&icacls, &arguments)?;
        // Nobody else can put anything in it from here on. This is about the moment before.
        let mut inside = std::fs::read_dir(folder).map_err(bad)?;
        if is_new && inside.next().is_some() {
            return Err(format!(
                "somebody else put files into {name}. Remove it first"
            ));
        }
        Ok(())
    }

    fn grant(folder: &Path, who: &str, what: &str) -> Result<(), String> {
        let folder = folder.display().to_string();
        let right = format!("{who}:(OI)(CI){what}");
        let arguments = [folder.as_str(), "/grant:r", &right, "/q"];
        tool(&own("icacls.exe"), &arguments).map(drop)
    }

    pub fn install(data: &Path, how: &Install) -> Result<(), String> {
        if how.user.is_some() {
            return Err("on Windows it always runs as a user of its own".into());
        }
        let access = ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
        let manager = ServiceManager::local_computer(None::<&str>, access).map_err(plain)?;
        let mounts = PathBuf::from(format!(r"{}\Remotarium", drive()));
        prepare(data)?;
        is_ours(data)?;
        let settings = data.join("remotarium.db");
        if settings.exists() {
            is_safe(&settings)?;
        }
        prepare(&mounts)?;
        let access = ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::START;
        let old = find(access)?;
        if let Some(old) = &old {
            end(old)?;
        }
        let done = renew(&manager, data, &mounts, how);
        if let (Err(_), Some(old)) = (&done, old) {
            // It ran before, so it goes on as well as it can.
            let _ = old.start::<&str>(&[]);
        }
        done
    }

    fn renew(
        manager: &ServiceManager,
        data: &Path,
        mounts: &Path,
        how: &Install,
    ) -> Result<(), String> {
        let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
        let program = PathBuf::from(base).join(r"Remotarium server\remotarium-cli.exe");
        place(&program)?;
        let arguments = how.arguments(data, Some(&mounts.display().to_string()));
        let info = ServiceInfo {
            name: NAME.into(),
            display_name: NAME.into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: program.clone(),
            launch_arguments: arguments.into_iter().map(Into::into).collect(),
            dependencies: vec![],
            account_name: Some(ACCOUNT.into()),
            account_password: None,
        };
        let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
        let service = match find(access)? {
            Some(s) => s.change_config(&info).map(|()| s),
            None => manager.create_service(&info, access),
        };
        let service = service.map_err(plain)?;
        let again = |after| ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(after),
        };
        let configure = || {
            service
                .set_description("Copies, syncs, mounts and shares cloud storage with rclone.")?;
            service.set_preshutdown_timeout(PATIENCE)?;
            // Also when it could not start, such as while something else uses the port.
            service.set_failure_actions_on_non_crash_failures(true)?;
            service.update_failure_actions(ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![again(5), again(30), again(120)]),
            })
        };
        configure().map_err(plain)?;
        // Windows knows the account only once there is the service.
        grant(data, ACCOUNT, "F")?;
        grant(mounts, ACCOUNT, "F")?;
        grant(mounts, USERS, "RX")?;
        firewall(&program, how.port)?;
        let _ = std::fs::remove_file(data.join(LOG));
        match service.start::<&str>(&[]) {
            Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(RUNS) => {}
            started => started.map_err(plain)?,
        }
        eprintln!("It runs as the user {ACCOUNT}, who can't open your own folders.");
        eprintln!("To let it use one: icacls FOLDER /grant \"{ACCOUNT}:(OI)(CI)M\"");
        let mounts = mounts.display();
        eprintln!("Mounts are in {mounts}, because nobody else sees drive letters of a service.");
        eprintln!("Everybody who uses this computer can read what is mounted there.");
        eprintln!("For its commands, use \"{}\"\n", program.display());
        Ok(())
    }

    pub fn way_into(folder: &Path) -> Option<String> {
        let folder = folder.display().to_string();
        // Terminals would replace these by something else, even between quotes.
        if folder.contains(['$', '`', '%', '"']) {
            return None;
        }
        // Before the closing quote, a backslash means something else.
        let folder = match folder.strip_suffix('\\') {
            Some(root) if root.ends_with(':') => folder,
            Some(rest) => format!("\"{rest}\""),
            None => format!("\"{folder}\""),
        };
        Some(format!("icacls {folder} /grant \"{ACCOUNT}:(OI)(CI)M\""))
    }

    /// Lets others in, but only in networks that count as private.
    fn firewall(program: &Path, port: u16) -> Result<(), String> {
        forget_firewall();
        let (name, program) = (
            format!("name={RULE}"),
            format!("program={}", program.display()),
        );
        let ports = format!("localport={port},5353");
        let rule = ["advfirewall", "firewall", "add", "rule", &name, "dir=in"];
        let what = ["action=allow", "protocol=UDP", &ports, &program];
        let who = ["profile=private,domain"];
        tool(&own("netsh.exe"), &[&rule[..], &what, &who].concat()).map(drop)
    }
    fn forget_firewall() {
        let name = format!("name={RULE}");
        let _ = tool(
            &own("netsh.exe"),
            &["advfirewall", "firewall", "delete", "rule", &name],
        );
    }

    /// A new folder outside of the person's own ones can be read by everybody here.
    pub fn close_to_others(folder: &Path) -> Result<(), String> {
        let me = tool(&own("whoami.exe"), &[])?;
        let all = [SYSTEM, ADMINS, &me].map(|who| format!("{who}:(OI)(CI)F"));
        let folder = folder.display().to_string();
        let mut arguments = vec![folder.as_str(), "/inheritance:r", "/grant:r"];
        arguments.extend(all.iter().map(String::as_str));
        arguments.push("/q");
        tool(&own("icacls.exe"), &arguments).map(drop)
    }

    pub fn uninstall() -> Result<(), String> {
        let access = ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE;
        let service = find(access)?.ok_or("the service is not installed")?;
        end(&service)?;
        service.delete().map_err(plain)?;
        forget_firewall();
        Ok(())
    }

    pub fn status() -> Result<String, String> {
        let Some(service) = find(ServiceAccess::QUERY_STATUS)? else {
            return Ok("The service is not installed.".into());
        };
        let status = service.query_status().map_err(plain)?;
        Ok(match status.current_state {
            ServiceState::Running => "The service runs.",
            ServiceState::StartPending => "The service is starting.",
            ServiceState::StopPending => "The service is ending.",
            _ => "The service is installed, but does not run.",
        }
        .into())
    }

    /// What Windows started us with. It calls a function that gets nothing.
    static STARTED: OnceLock<(PathBuf, Run)> = OnceLock::new();

    pub fn start(data: PathBuf, how: &Run) -> Result<(), String> {
        let _ = STARTED.set((data, how.clone()));
        service_dispatcher::start(NAME, ffi_main)
            .map_err(|_| "only Windows can start this. See `remotarium-cli service install`".into())
    }

    define_windows_service!(ffi_main, service_main);

    fn service_main(_: Vec<OsString>) {
        let Some((data, how)) = STARTED.get() else {
            return;
        };
        let (tx, rx) = channel();
        let handler = move |what| match what {
            ServiceControl::Stop | ServiceControl::Preshutdown => {
                let _ = tx.send(());
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(status) = service_control_handler::register(NAME, handler) else {
            return;
        };
        let set = move |state, wait, code| {
            let accepts = match state {
                ServiceState::Running => {
                    ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN
                }
                _ => ServiceControlAccept::empty(),
            };
            let _ = status.set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: state,
                controls_accepted: accepts,
                exit_code: code,
                checkpoint: 0,
                wait_hint: wait,
                process_id: None,
            });
        };
        let fine = ServiceExitCode::Win32(0);
        set(ServiceState::StartPending, PATIENCE, fine);
        let log = data.join(LOG);
        let server = match open(data, how) {
            Ok(s) => s,
            Err(e) => {
                let _ = std::fs::write(log, format!("{e}\n"));
                let failed = ServiceExitCode::ServiceSpecific(1);
                return set(ServiceState::Stopped, Duration::ZERO, failed);
            }
        };
        let _ = std::fs::remove_file(log);
        set(ServiceState::Running, Duration::ZERO, fine);
        let handle = server.handle();
        std::thread::spawn(move || {
            if rx.recv().is_ok() {
                set(ServiceState::StopPending, PATIENCE, fine);
                handle.stop();
            }
        });
        server.run();
        set(ServiceState::Stopped, Duration::ZERO, fine);
    }
}

#[cfg(windows)]
pub(super) use system::close_to_others;
pub(super) use system::{install, is_installed, start, status, uninstall};
