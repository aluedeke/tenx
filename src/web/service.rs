//! `tenx web service install|uninstall|status`: `tenx web` as a per-user
//! service — a LaunchAgent on macOS, a systemd user unit on Linux — started
//! at login and restarted if it exits, instead of a terminal or `nohup`
//! keeping it alive. What the files say is `tenx_core::service`.
//!
//! On macOS it runs in launchd's user domain (`user/<uid>`, boot to
//! shutdown), not the screen login's (`gui/<uid>`), which a WindowServer crash
//! or a logout ends along with every agent in it. launchd loads nothing into
//! the user domain from `~/Library/LaunchAgents` by itself, so a second, tiny
//! agent of the screen login (the loader) loads it at each login; `install`
//! loads it at once, and until a screen login after a restart, every `tenx`
//! launch loads it when it runs nowhere (`ensure_loaded`) — an SSH login
//! alone starts nothing.
//! An install from an earlier release, in `gui/<uid>`, is moved by the next
//! `install` or `restart`.
//!
//! The service starts with launchd's/systemd's bare environment, and if the
//! tmux server isn't up yet `tenx web` starts it — so every pane would
//! inherit that environment. The installing shell's `PATH` (and locale) is
//! written into the unit, so agents, `git` and `gh` resolve as they do for
//! you.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use tenx_core::service::{self, Unit};

const LABEL: &str = "io.github.aluedeke.tenx.web";
const LOADER_LABEL: &str = "io.github.aluedeke.tenx.web.loader";
const SYSTEMD_NAME: &str = "tenx-web.service";

fn home() -> Result<PathBuf> {
    crate::workspace::home_dir()
}

fn log_path() -> Result<PathBuf> {
    Ok(home()?.join(".config").join("tenx").join(crate::push::LOG_FILE))
}

fn plist_path() -> Result<PathBuf> {
    Ok(home()?.join("Library").join("LaunchAgents").join(format!("{LABEL}.plist")))
}

fn loader_path() -> Result<PathBuf> {
    Ok(home()?.join("Library").join("LaunchAgents").join(format!("{LOADER_LABEL}.plist")))
}

fn systemd_path() -> Result<PathBuf> {
    Ok(home()?.join(".config").join("systemd").join("user").join(SYSTEMD_NAME))
}

fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

fn run(cmd: &mut Command) -> Result<std::process::Output> {
    let out = cmd.output().with_context(|| format!("run {cmd:?}"))?;
    Ok(out)
}

fn check(cmd: &mut Command) -> Result<()> {
    let out = run(cmd)?;
    if !out.status.success() {
        bail!("{cmd:?} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Write `contents` to `path` atomically (a temp file renamed over it).
fn write(path: &PathBuf, contents: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

/// The program the service runs: the path of this `tenx` as you reach it —
/// `~/.cargo/bin/tenx`, `/opt/homebrew/bin/tenx` — not with symlinks
/// resolved, since Homebrew's link target is a versioned Cellar directory that
/// an upgrade deletes; or, on macOS, the release's signed `tenx.app` through
/// Homebrew's `opt` link, so the privacy permissions macOS asks for once
/// outlive upgrades (`tenx_core::service::service_program`). Either way
/// replacing the binary and `service restart` is an upgrade.
fn program() -> Result<PathBuf> {
    let bin = crate::tmux::self_bin()?;
    if !cfg!(target_os = "macos") {
        return Ok(bin);
    }
    let real = bin.canonicalize().unwrap_or_else(|_| bin.clone());
    let opt = service::homebrew_opt(&bin);
    let keg = opt.as_ref().and_then(|o| o.canonicalize().ok());
    let app = opt.as_ref().is_some_and(|o| o.join(service::APP_PROGRAM).is_file());
    Ok(service::service_program(&bin, &real, keg.as_deref(), app))
}

/// [`program`], for a `tenx` that is Homebrew's `bin/tenx` (its `opt/tenx`
/// exists) only.
fn homebrew_program() -> Option<PathBuf> {
    let bin = crate::tmux::self_bin().ok()?;
    service::homebrew_opt(&bin).filter(|o| o.exists())?;
    program().ok()
}

fn domain() -> String {
    service::launchd_domain(uid())
}

/// Unload the service from `domain` if it is loaded there (fails harmlessly
/// when it isn't). `bootout` returns before the job is gone, and a
/// `bootstrap` racing it fails with "Input/output error" — so wait for it to
/// disappear.
fn unload_from(domain: &str) -> Result<()> {
    let target = format!("{domain}/{LABEL}");
    if !loaded_in(domain)? {
        return Ok(());
    }
    let out = run(Command::new("launchctl").args(["bootout", &target]))?;
    for _ in 0..50 {
        if !loaded_in(domain)? {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // Still there: loading a second copy would only fight it for the port.
    bail!(
        "could not unload {target} ({}): run `launchctl bootout {target}` at the Mac, then this again",
        String::from_utf8_lossy(&out.stderr).trim()
    )
}

/// launchd has the service loaded in `domain`.
fn loaded_in(domain: &str) -> Result<bool> {
    Ok(run(Command::new("launchctl").args(["print", &format!("{domain}/{LABEL}")]))?.status.success())
}

/// Write the loader that puts the service into the user domain at each login.
fn write_loader(service_plist: &Path) -> Result<()> {
    let text = service::launchd_loader_plist(LOADER_LABEL, uid(), &service_plist.to_string_lossy());
    write(&loader_path()?, &text)
}

/// (Re)load the LaunchAgent at `path` into the user domain, taking it out of
/// the screen login's (an earlier release's) and the user domain first; the
/// load is retried a few times (see [`unload_from`]).
fn reload_plist(path: &Path) -> Result<()> {
    let domain = domain();
    unload_from(&service::old_launchd_domain(uid()))?;
    unload_from(&domain)?;
    let mut attempt = 0;
    loop {
        match check(Command::new("launchctl").args(["bootstrap", &domain]).arg(path)) {
            Ok(()) => return Ok(()),
            Err(_) if attempt < 5 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(e) => return Err(e),
        }
    }
}

pub fn install(listen: &str, port: u16, dev_origins: &[String]) -> Result<()> {
    let _lock = lock()?;
    let program = program()?;
    let mut args = vec!["web".to_string(), "--listen".into(), listen.to_string(), "--port".into(), port.to_string()];
    for o in dev_origins {
        args.push("--dev-origin".into());
        args.push(o.clone());
    }
    let mut env = Vec::new();
    for key in ["PATH", "LANG", "LC_ALL", "LC_CTYPE"] {
        if let Ok(v) = std::env::var(key) {
            env.push((key.to_string(), v));
        }
    }
    let log = log_path()?;
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let unit = Unit {
        label: LABEL.into(),
        program: program.to_string_lossy().into_owned(),
        args,
        env,
        log: log.to_string_lossy().into_owned(),
    };

    if cfg!(target_os = "macos") {
        let path = plist_path()?;
        write(&path, &service::launchd_plist(&unit))?;
        write_loader(&path)?;
        reload_plist(&path)?;
        println!("installed {}", path.display());
    } else {
        let path = systemd_path()?;
        write(&path, &service::systemd_unit(&unit))?;
        check(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
        check(Command::new("systemctl").args(["--user", "enable", "--now", SYSTEMD_NAME]))?;
        check(Command::new("systemctl").args(["--user", "restart", SYSTEMD_NAME]))?;
        println!("installed {}", path.display());
        println!("  (to keep it running while you're logged out: loginctl enable-linger)");
    }
    println!("  runs {} {}", unit.program, unit.args.join(" "));
    println!("  log  {}", log.display());
    if let Ok(token) = super::token::load_or_create(false) {
        println!("  open http://{listen}:{port}/?token={token}");
    }
    println!("A `tenx web` you started yourself on the same port must be stopped, or the service can't bind it.");
    Ok(())
}

/// Restart it — onto a replaced binary after an upgrade, on macOS onto the
/// program Homebrew's tenx wants when that changed. Nothing to do (and
/// no error) when it isn't installed, so `make install` can always call it.
pub fn restart() -> Result<()> {
    let _lock = lock()?;
    if cfg!(target_os = "macos") {
        if !plist_path()?.exists() {
            println!("tenx web service not installed — nothing to restart");
            return Ok(());
        }
        // Homebrew's tenx wants another program than the one it runs now —
        // the app arrived with an upgrade, `make install` put a test version
        // in front of it, `make uninstall` took it away: point the plist at
        // it and reload. Never for any other tenx (`cargo run` in a task's
        // checkout): its path goes away with the checkout. And when this
        // tenx can't be located, a plain restart is still the better answer.
        let path = plist_path()?;
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        // Installed by a release that ran it in the screen login's domain (or
        // still loaded there): rewrite it for the user domain, with the
        // loader, and move it. The program Homebrew's tenx wants is put in
        // on the same reload.
        let want = homebrew_program().map(|p| p.to_string_lossy().into_owned());
        let plan = service::restart_plan(&text, want.as_deref(), loaded_in(&service::old_launchd_domain(uid()))?);
        if want.as_deref().is_some_and(|w| service::launchd_program(&text).is_some_and(|have| have != w)) && plan.repoint.is_none() {
            bail!("{}: can't find its program to replace (ProgramArguments)", path.display());
        }
        if plan.reloads() {
            let new = plan.rewrite.as_deref().unwrap_or(&text);
            let had_loader = loader_path()?.exists();
            write(&path, new)?;
            write_loader(&path)?;
            if let Err(e) = reload_plist(&path) {
                // Don't leave it stopped: the file as it was, loaded again in
                // the domain that takes it, unless it still runs somewhere.
                write(&path, &text)?;
                if !had_loader && !service::says_background(&text) {
                    let _ = std::fs::remove_file(loader_path()?);
                }
                let back = if service::says_background(&text) { domain() } else { service::old_launchd_domain(uid()) };
                let anywhere = loaded_in(&domain()).unwrap_or(false) || loaded_in(&service::old_launchd_domain(uid())).unwrap_or(false);
                if !anywhere {
                    if let Err(again) = check(Command::new("launchctl").args(["bootstrap", &back]).arg(&path)) {
                        return Err(e.context(format!("tenx web service restart failed, and loading it again in {back} too: {again}")));
                    }
                }
                return Err(e.context("tenx web service restart failed; the service was put back as it was"));
            }
            if plan.moved {
                println!("moved tenx web to launchd's user domain (the screen login's ends with a logout or a WindowServer crash)");
            }
            match plan.repoint {
                Some((have, want)) => println!("restarted tenx web, now running {want} (was {have})"),
                None => println!("restarted tenx web"),
            }
            return Ok(());
        }
        if !loader_path()?.exists() {
            write_loader(&path)?;
        }
        let domain = domain();
        // Installed but not loaded (a failed load, a `bootout` by hand): load
        // it, which starts it.
        if !run(Command::new("launchctl").args(["kickstart", "-k", &format!("{domain}/{LABEL}")]))?.status.success() {
            check(Command::new("launchctl").args(["bootstrap", &domain]).arg(plist_path()?))?;
        }
    } else {
        if !systemd_path()?.exists() {
            println!("tenx web service not installed — nothing to restart");
            return Ok(());
        }
        check(Command::new("systemctl").args(["--user", "restart", SYSTEMD_NAME]))?;
    }
    println!("restarted tenx web");
    Ok(())
}

/// Start the installed service when launchd runs it nowhere and nobody is
/// logged in at the screen, whose loader would have loaded it
/// (`tenx_core::service::load_on_launch`). Called on every `tenx` launch,
/// an SSH login's too; best-effort and silent, since it runs before tmux
/// takes the terminal. macOS only: systemd starts a user unit by itself.
///
/// The tmux server is started first, from this launch: `tenx web` starts it
/// too when it's down, and the two racing for the session would fail this
/// launch — and a server the service started would give every pane launchd's
/// bare environment instead of the login shell's. A failed load is a line in
/// `web.log`.
pub fn ensure_loaded() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Ok(path) = plist_path() else { return };
    if !path.exists() {
        return;
    }
    let user = domain();
    // The common case — it runs — costs one `launchctl`.
    if loaded_in(&user).unwrap_or(true) {
        return;
    }
    // Never between a `service restart`/`uninstall`'s unload and its load.
    let Ok(Some(_lock)) = try_lock() else { return };
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let old = service::old_launchd_domain(uid());
    // The screen login's domain exists while someone is logged in there.
    let screen_login = run(Command::new("launchctl").args(["print", &old])).map(|o| o.status.success()).unwrap_or(true);
    let in_old = loaded_in(&old).unwrap_or(true);
    let other_server = std::env::var_os("TENX_TMUX_SOCKET").is_some_and(|s| !s.is_empty());
    if !service::load_on_launch(&text, loaded_in(&user).unwrap_or(true), in_old, screen_login, other_server) {
        return;
    }
    if crate::tmux::ensure_session().is_err() {
        return;
    }
    let Ok(out) = run(Command::new("launchctl").args(["bootstrap", &user]).arg(&path)) else { return };
    // A screen login's loader may race this one: then it runs, and all is well.
    if !out.status.success() && !loaded_in(&user).unwrap_or(true) {
        if let Ok(log) = log_path() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(f, "tenx: could not start the web service at launch: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
        }
    }
}

/// `~/.config/tenx/web-service.lock`: held by `install`, `restart` and
/// `uninstall` while they change the service, so a `tenx` launch's
/// [`ensure_loaded`] never loads it in their gap.
fn lock_path() -> Result<PathBuf> {
    Ok(home()?.join(".config").join("tenx").join("web-service.lock"))
}

fn lock() -> Result<crate::git::RepoLock> {
    let path = lock_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::git::lock_file(&path)
}

/// [`lock`] without waiting: `None` while another process holds it.
fn try_lock() -> Result<Option<crate::git::RepoLock>> {
    let path = lock_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::git::try_lock_file(&path)
}

pub fn uninstall() -> Result<()> {
    let _lock = lock()?;
    if cfg!(target_os = "macos") {
        let path = plist_path()?;
        // The files go even when an unload fails, or the loader would load
        // the service again at the next login; the failure is reported last.
        let old = unload_from(&service::old_launchd_domain(uid()));
        let unloaded = unload_from(&domain()).and(old);
        // The loader ran at login and is done; take it out of the screen
        // login's domain with its file (fails harmlessly when it isn't there).
        let _ = run(Command::new("launchctl").args(["bootout", &format!("{}/{LOADER_LABEL}", service::old_launchd_domain(uid()))]));
        let loader = loader_path()?;
        if loader.exists() {
            std::fs::remove_file(&loader).with_context(|| format!("remove {}", loader.display()))?;
        }
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
            println!("removed {}", path.display());
        } else {
            println!("not installed");
        }
        unloaded?;
    } else {
        let path = systemd_path()?;
        let _ = run(Command::new("systemctl").args(["--user", "disable", "--now", SYSTEMD_NAME]));
        if path.exists() {
            std::fs::remove_file(&path)?;
            let _ = run(Command::new("systemctl").args(["--user", "daemon-reload"]));
            println!("removed {}", path.display());
        } else {
            println!("not installed");
        }
    }
    Ok(())
}

pub fn status() -> Result<()> {
    if cfg!(target_os = "macos") {
        let path = plist_path()?;
        if !path.exists() {
            println!("not installed (tenx web service install)");
            return Ok(());
        }
        let out = run(Command::new("launchctl").args(["print", &format!("{}/{LABEL}", domain())]))?;
        if !out.status.success() {
            let old = format!("{}/{LABEL}", service::old_launchd_domain(uid()));
            if loaded_in(&service::old_launchd_domain(uid()))? {
                println!("installed ({}), running in {old}, which a logout ends: `tenx web service restart` moves it", path.display());
            } else {
                println!("installed ({}) but not loaded", path.display());
            }
            return Ok(());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let field = |name: &str| {
            text.lines().map(str::trim).find_map(|l| l.strip_prefix(name).map(|v| v.trim_start_matches([' ', '=']).trim().to_string()))
        };
        println!("installed {}", path.display());
        if loaded_in(&service::old_launchd_domain(uid()))? {
            println!("  also loaded in {}, which a logout ends: `tenx web service restart` takes it out", service::old_launchd_domain(uid()));
        }
        if let Some(program) = field("program") {
            println!("  runs  {program}");
        }
        println!("  state {}", field("state").unwrap_or_else(|| "?".into()));
        if let Some(pid) = field("pid") {
            println!("  pid   {pid}");
        }
        if let Some(code) = field("last exit code") {
            println!("  last exit {code}");
        }
    } else {
        let out = run(Command::new("systemctl").args(["--user", "status", "--no-pager", SYSTEMD_NAME]))?;
        print!("{}", String::from_utf8_lossy(&out.stdout));
    }
    println!("  log   {}", log_path()?.display());
    Ok(())
}
