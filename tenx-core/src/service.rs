//! A long-running tenx process as a per-user service: the text of a macOS
//! LaunchAgent plist and a systemd user unit. The binary writes and loads
//! them (`tenx web service install`); what they say is decided here.

use std::path::{Path, PathBuf};

/// A process to run at login and keep running.
pub struct Unit {
    /// launchd label / systemd description.
    pub label: String,
    /// Absolute path of the program.
    pub program: String,
    pub args: Vec<String>,
    /// Environment for the process — launchd and systemd start it with
    /// almost none, and tmux panes it starts inherit it.
    pub env: Vec<(String, String)>,
    /// Where stdout and stderr go.
    pub log: String,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The launchd domain the macOS service runs in: `user/<uid>`, which lives
/// from boot to shutdown, not `gui/<uid>`, the screen login's. When
/// WindowServer crashes macOS logs the screen session out, and that domain
/// ends with every LaunchAgent in it, until someone logs in at the Mac again —
/// seen twice in one afternoon (a test browser leaking window captures), with
/// the user away from the Mac and `tenx web` the way to reach it.
pub fn launchd_domain(uid: u32) -> String {
    format!("user/{uid}")
}

/// The domain earlier releases loaded the service into, where an upgrade
/// finds it and takes it out (`tenx web service install`/`restart`).
pub fn old_launchd_domain(uid: u32) -> String {
    format!("gui/{uid}")
}

/// `~/Library/LaunchAgents/<label>.plist`: restarted whenever it exits (at
/// most every 10 s, so a port clash doesn't spin). `Background` keeps it out
/// of the screen login's domain — the login would load a second copy there,
/// which can't bind the port —, and only `launchctl bootstrap user/<uid>`
/// loads it: [`launchd_loader_plist`] at login, `service install` at once.
pub fn launchd_plist(u: &Unit) -> String {
    let mut args = format!("    <string>{}</string>\n", xml(&u.program));
    for a in &u.args {
        args.push_str(&format!("    <string>{}</string>\n", xml(a)));
    }
    let mut env = String::new();
    for (k, v) in &u.env {
        env.push_str(&format!("    <key>{}</key>\n    <string>{}</string>\n", xml(k), xml(v)));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{args}  </array>
  <key>EnvironmentVariables</key>
  <dict>
{env}  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>10</integer>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Background</string>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
        label = xml(&u.label),
        log = xml(&u.log),
    )
}

/// `~/Library/LaunchAgents/<label>.plist` of the loader: an ordinary agent of
/// the screen login, run once at each login, that loads the service
/// ([`launchd_plist`], at `service`) into [`launchd_domain`] — launchd itself
/// loads nothing there from `~/Library/LaunchAgents`. Loading one already
/// loaded only fails, so it is safe to run again.
pub fn launchd_loader_plist(label: &str, uid: u32, service: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/launchctl</string>
    <string>bootstrap</string>
    <string>{domain}</string>
    <string>{service}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#,
        label = xml(label),
        domain = launchd_domain(uid),
        service = xml(service),
    )
}

/// The program in the macOS app, inside a Homebrew keg.
pub const APP_PROGRAM: &str = "tenx.app/Contents/MacOS/tenx";

/// `<prefix>/opt/tenx` for Homebrew's `<prefix>/bin/tenx`: the link Homebrew
/// keeps pointing at the formula's current keg.
pub fn homebrew_opt(bin: &Path) -> Option<PathBuf> {
    let prefix = bin.parent()?.parent()?;
    Some(prefix.join("opt").join("tenx"))
}

/// The program the macOS service runs, for the `tenx` it was installed with.
///
/// macOS keeps a privacy permission (iCloud Drive and the like) for an app
/// under its bundle id, but for a bare binary under its path as well, and a
/// Homebrew keg's path changes with every version: `tenx web` as a plain
/// LaunchAgent asks again after each upgrade. The release's keg also holds a
/// signed `tenx.app`, so when `bin` resolves into the keg `opt` points at (its
/// real path is `opt_real`) and the app is there, the service runs the app
/// through `opt`, a path that outlives upgrades. Anything else — `cargo
/// install`, `make install`'s test version behind an unlinked formula — runs
/// `bin` as before.
pub fn service_program(bin: &Path, bin_real: &Path, opt_real: Option<&Path>, app_exists: bool) -> PathBuf {
    match (homebrew_opt(bin), opt_real) {
        (Some(opt), Some(keg)) if app_exists && bin_real.starts_with(keg) => opt.join(APP_PROGRAM),
        _ => bin.to_path_buf(),
    }
}

/// `<prefix>/bin/tenx` for the app [`service_program`] picked
/// (`<prefix>/opt/tenx/tenx.app/Contents/MacOS/tenx`): the path a `tenx web`
/// running as the app hands on to what it starts — the tmux config, the
/// watcher, panes —, so they run what `$(brew --prefix)/bin/tenx` is (the
/// release, or `make install`'s test version), as from anywhere else. Under
/// the service they stay the app's, for macOS's permissions, all the same:
/// those go by the process launchd started.
pub fn app_bin(program: &Path) -> Option<PathBuf> {
    let mut up = program.ancestors();
    let opt_tenx = up.nth(APP_PROGRAM.split('/').count())?;
    let prefix = opt_tenx.parent().filter(|o| o.ends_with("opt"))?.parent()?;
    (program.ends_with(APP_PROGRAM) && opt_tenx.ends_with("tenx")).then(|| prefix.join("bin").join("tenx"))
}

fn unxml(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The range of the program's path (the first `ProgramArguments` string) in
/// a plist [`launchd_plist`] wrote.
fn program_span(plist: &str) -> Option<std::ops::Range<usize>> {
    let args = plist.find("<key>ProgramArguments</key>")?;
    let start = args + plist[args..].find("<string>")? + "<string>".len();
    let end = start + plist[start..].find("</string>")?;
    Some(start..end)
}

/// The program an installed plist runs.
pub fn launchd_program(plist: &str) -> Option<String> {
    program_span(plist).map(|r| unxml(&plist[r]))
}

/// The plist with its program replaced, everything else kept.
pub fn with_launchd_program(plist: &str, program: &str) -> Option<String> {
    let r = program_span(plist)?;
    Some(format!("{}{}{}", &plist[..r.start], xml(program), &plist[r.end..]))
}

/// The value of `LimitLoadToSessionType` when it is a single string, and
/// where that string's text sits.
fn session_type_span(plist: &str) -> Option<std::ops::Range<usize>> {
    let key = plist.find("<key>LimitLoadToSessionType</key>")? + "<key>LimitLoadToSessionType</key>".len();
    let rest = &plist[key..];
    let open = rest.find('<')?;
    let start = key + open + "<string>".len();
    rest[open..].starts_with("<string>").then_some(())?;
    let end = start + plist[start..].find("</string>")?;
    Some(start..end)
}

/// An installed plist made loadable into [`launchd_domain`]: with
/// `LimitLoadToSessionType` `Background`, everything else kept — added to a
/// plist from a release that ran the service in the screen login's domain,
/// or put in place of another single session type. `None` when it already
/// says `Background`, or when it can't be changed safely (a list of types,
/// not a plist).
pub fn with_background_session(plist: &str) -> Option<String> {
    if plist.contains("<key>LimitLoadToSessionType</key>") {
        let r = session_type_span(plist)?;
        return (plist[r.clone()].trim() != "Background").then(|| format!("{}Background{}", &plist[..r.start], &plist[r.end..]));
    }
    let end = plist.rfind("</dict>")?;
    Some(format!("{}  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n{}", &plist[..end], &plist[end..]))
}

/// What `tenx web service restart` does with an installed plist.
#[derive(Debug, PartialEq, Eq)]
pub struct RestartPlan {
    /// The plist to write before reloading, when it changes.
    pub rewrite: Option<String>,
    /// It ran in the screen login's domain and moves to the user domain.
    pub moved: bool,
    /// The program changes: (from, to).
    pub repoint: Option<(String, String)>,
}

impl RestartPlan {
    /// Unload and load again (the file changed), rather than a plain restart.
    pub fn reloads(&self) -> bool {
        self.rewrite.is_some()
    }
}

/// [`RestartPlan`] for the installed `plist`, `want` being the program
/// Homebrew's tenx wants it to run (see `service_program`), if any.
/// `loaded_in_old_domain`: launchd has it in [`old_launchd_domain`] — then it
/// is reloaded (which moves it) even when the file needs no change.
pub fn restart_plan(plist: &str, want: Option<&str>, loaded_in_old_domain: bool) -> RestartPlan {
    let moved_text = with_background_session(plist);
    let text = moved_text.clone().unwrap_or_else(|| plist.to_string());
    // Moved only into a domain that will take it: a file that doesn't end up
    // saying Background (a list of session types) stays where it is.
    let moved = says_background(&text) && (moved_text.is_some() || loaded_in_old_domain);
    let repointed = want.and_then(|want| {
        let have = launchd_program(&text).filter(|have| have != want)?;
        Some(((have, want.to_string()), with_launchd_program(&text, want)?))
    });
    let (repoint, text) = match repointed {
        Some((r, t)) => (Some(r), t),
        None => (None, text),
    };
    let rewrite = (moved || repoint.is_some()).then_some(text);
    RestartPlan { rewrite, moved, repoint }
}

/// The plist's `LimitLoadToSessionType` is the single string `Background`.
pub fn says_background(plist: &str) -> bool {
    session_type_span(plist).is_some_and(|r| plist[r].trim() == "Background")
}

/// A `tenx` launch loads the installed service into the user domain when
/// launchd runs it nowhere and nobody is logged in at the screen. The loader
/// that loads it at each login is an agent of the screen login, so after a
/// restart nothing starts `tenx web` until someone logs in there — an SSH
/// login alone never does. While a screen login exists its loader had its
/// turn, so a service that runs nowhere was stopped on purpose or failed to
/// load, and is left alone. Only a user-domain install (`Background`): an
/// older one belongs to the screen login's domain, which `service restart`
/// moves. Never for a tenx on another tmux server (`TENX_TMUX_SOCKET`,
/// `make try`): the service would start the default one.
pub fn load_on_launch(plist: &str, loaded_in_user_domain: bool, loaded_in_old_domain: bool, screen_login: bool, other_tmux_server: bool) -> bool {
    says_background(plist) && !loaded_in_user_domain && !loaded_in_old_domain && !screen_login && !other_tmux_server
}

/// systemd's quoting for one word of `ExecStart=` / `Environment=`.
fn systemd_word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-:=,+@".contains(c)) {
        return s.to_string();
    }
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"))
}

/// `~/.config/systemd/user/<name>.service`: enabled for the user's session,
/// restarted when it exits.
pub fn systemd_unit(u: &Unit) -> String {
    let exec: Vec<String> = std::iter::once(&u.program).chain(&u.args).map(|a| systemd_word(a)).collect();
    let env: String = u.env.iter().map(|(k, v)| format!("Environment={}\n", systemd_word(&format!("{k}={v}")))).collect();
    format!(
        "[Unit]\nDescription={label}\n\n[Service]\nExecStart={exec}\n{env}Restart=always\nRestartSec=10\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n",
        label = u.label,
        exec = exec.join(" "),
        log = u.log,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> Unit {
        Unit {
            label: "io.github.aluedeke.tenx.web".into(),
            program: "/Users/a b/bin/tenx".into(),
            args: vec!["web".into(), "--port".into(), "7070".into()],
            env: vec![("PATH".into(), "/opt/homebrew/bin:/usr/bin".into())],
            log: "/Users/a/.config/tenx/web.log".into(),
        }
    }

    #[test]
    fn the_plist_runs_at_login_and_keeps_running() {
        let p = launchd_plist(&unit());
        assert!(p.contains("<string>io.github.aluedeke.tenx.web</string>"));
        assert!(p.contains("<string>/Users/a b/bin/tenx</string>\n    <string>web</string>\n    <string>--port</string>\n    <string>7070</string>"));
        assert!(p.contains("<key>PATH</key>\n    <string>/opt/homebrew/bin:/usr/bin</string>"));
        assert!(p.contains("<key>RunAtLoad</key>\n  <true/>") && p.contains("<key>KeepAlive</key>\n  <true/>"));
        assert!(p.contains("<key>StandardErrorPath</key>\n  <string>/Users/a/.config/tenx/web.log</string>"));
    }

    #[test]
    fn the_service_lives_in_the_user_domain_not_the_screen_logins() {
        assert_eq!(launchd_domain(501), "user/501");
        assert_eq!(old_launchd_domain(501), "gui/501");
        // Without it the screen login would load a second copy into its own domain.
        assert!(launchd_plist(&unit()).contains("<key>LimitLoadToSessionType</key>\n  <string>Background</string>"));
    }

    #[test]
    fn an_older_plist_gets_the_background_session_and_keeps_the_rest() {
        let old = launchd_plist(&unit()).replace("  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n", "");
        let new = with_background_session(&old).unwrap();
        assert!(new.contains("  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n</dict>\n</plist>\n"));
        assert_eq!(new.replace("  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n", ""), old);
        assert_eq!(launchd_program(&new), launchd_program(&old));
        // Already there (written by this release), or not a plist at all: left alone.
        assert_eq!(with_background_session(&new), None);
        assert_eq!(with_background_session("garbage"), None);
    }

    #[test]
    fn another_session_type_becomes_background() {
        let aqua = launchd_plist(&unit()).replace("<string>Background</string>", "<string>Aqua</string>");
        assert_eq!(with_background_session(&aqua).unwrap(), launchd_plist(&unit()));
        // plutil's layout, tabs and all.
        let tabs = "<dict>\n\t<key>LimitLoadToSessionType</key>\n\t<string>Background</string>\n</dict>";
        assert_eq!(with_background_session(tabs), None);
        // A list of session types is left alone: not ours to rewrite.
        assert_eq!(with_background_session("<dict><key>LimitLoadToSessionType</key><array><string>Aqua</string></array></dict>"), None);
    }

    #[test]
    fn a_launch_loads_a_user_domain_service_that_runs_nowhere() {
        let plist = launchd_plist(&unit());
        // After a restart with no screen login yet (an SSH login only).
        assert!(load_on_launch(&plist, false, false, false, false));
        // Already running, in either domain: left alone.
        assert!(!load_on_launch(&plist, true, false, false, false));
        assert!(!load_on_launch(&plist, false, true, false, false));
        // Someone is logged in at the screen: its loader had its turn, so a
        // service that runs nowhere was stopped on purpose.
        assert!(!load_on_launch(&plist, false, false, true, false));
        // A tenx on another tmux server (`make try`) leaves the real one alone.
        assert!(!load_on_launch(&plist, false, false, false, true));
        // An older install for the screen login's domain: `service restart` moves it.
        let aqua = plist.replace("<string>Background</string>", "<string>Aqua</string>");
        assert!(!load_on_launch(&aqua, false, false, false, false));
        let none = plist.replace("  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n", "");
        assert!(!load_on_launch(&none, false, false, false, false));
    }

    #[test]
    fn restart_moves_repoints_or_just_restarts() {
        let current = launchd_plist(&unit());
        let old = current.replace("  <key>LimitLoadToSessionType</key>\n  <string>Background</string>\n", "");
        // Nothing to change: a plain restart.
        assert_eq!(restart_plan(&current, Some("/Users/a b/bin/tenx"), false), RestartPlan { rewrite: None, moved: false, repoint: None });
        assert!(!restart_plan(&current, None, false).reloads());
        // An older install: moved, file rewritten.
        let p = restart_plan(&old, None, false);
        assert!(p.moved && p.reloads() && p.repoint.is_none());
        assert_eq!(p.rewrite, with_background_session(&old));
        // The file is right, but launchd still has it in the screen login's domain: reload moves it.
        let p = restart_plan(&current, None, true);
        assert!(p.moved && p.rewrite.as_deref() == Some(current.as_str()));
        // Both at once: one rewrite with the new program and the session type.
        let p = restart_plan(&old, Some("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx"), false);
        assert_eq!(p.repoint, Some(("/Users/a b/bin/tenx".into(), "/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx".into())));
        let text = p.rewrite.unwrap();
        assert!(text.contains("<string>Background</string>"));
        assert_eq!(launchd_program(&text).as_deref(), Some("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx"));
        // A list of session types, loaded in the screen login's domain: not moved, the user domain would refuse it.
        let list = old.replace("</dict>\n</plist>", "  <key>LimitLoadToSessionType</key>\n  <array><string>Aqua</string></array>\n</dict>\n</plist>");
        assert_eq!(restart_plan(&list, None, true), RestartPlan { rewrite: None, moved: false, repoint: None });
    }

    #[test]
    fn the_loader_bootstraps_the_service_into_the_user_domain_at_login() {
        let p = launchd_loader_plist("io.github.aluedeke.tenx.web.loader", 501, "/Users/a b/Library/LaunchAgents/x&y.plist");
        assert!(p.contains("<string>io.github.aluedeke.tenx.web.loader</string>"));
        assert!(p.contains(
            "<string>/bin/launchctl</string>\n    <string>bootstrap</string>\n    <string>user/501</string>\n    <string>/Users/a b/Library/LaunchAgents/x&amp;y.plist</string>"
        ));
        assert!(p.contains("<key>RunAtLoad</key>\n  <true/>"));
        // Runs once per login and exits: never kept alive, never a Background agent itself.
        assert!(!p.contains("KeepAlive") && !p.contains("LimitLoadToSessionType"));
    }

    #[test]
    fn plist_values_are_escaped() {
        let mut u = unit();
        u.args.push("--dev-origin=http://x?a=1&b=<2>".into());
        assert!(launchd_plist(&u).contains("<string>--dev-origin=http://x?a=1&amp;b=&lt;2&gt;</string>"));
    }

    #[test]
    fn homebrew_runs_the_app_through_opt_anything_else_the_binary() {
        let bin = Path::new("/opt/homebrew/bin/tenx");
        let keg = Path::new("/opt/homebrew/Cellar/tenx/0.32.0");
        let real = keg.join("bin/tenx");
        let app = PathBuf::from("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx");
        assert_eq!(service_program(bin, &real, Some(keg), true), app);
        // A release without the app (Intel, or one from before it).
        assert_eq!(service_program(bin, &real, Some(keg), false), bin);
        // `make install`: bin/tenx links to the test version, opt still to the keg.
        let test = Path::new("/Users/a/.local/share/tenx/test-version/tenx");
        assert_eq!(service_program(bin, test, Some(keg), true), bin);
        // `cargo install`: no Homebrew at all.
        let cargo = Path::new("/Users/a/.cargo/bin/tenx");
        assert_eq!(service_program(cargo, cargo, None, false), cargo);
    }

    #[test]
    fn the_app_hands_on_homebrews_bin_tenx() {
        let app = Path::new("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx");
        assert_eq!(app_bin(app), Some(PathBuf::from("/opt/homebrew/bin/tenx")));
        assert_eq!(app_bin(Path::new("/usr/local/opt/tenx/tenx.app/Contents/MacOS/tenx")), Some(PathBuf::from("/usr/local/bin/tenx")));
        for other in ["/opt/homebrew/bin/tenx", "/Users/a/tenx.app/Contents/MacOS/tenx", "/x/opt/other/tenx.app/Contents/MacOS/tenx", "/tenx.app/Contents/MacOS/tenx"] {
            assert_eq!(app_bin(Path::new(other)), None, "{other}");
        }
    }

    #[test]
    fn the_program_of_an_installed_plist_is_read_and_replaced() {
        let p = launchd_plist(&unit());
        assert_eq!(launchd_program(&p).as_deref(), Some("/Users/a b/bin/tenx"));
        let q = with_launchd_program(&p, "/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx").unwrap();
        assert_eq!(launchd_program(&q).as_deref(), Some("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx"));
        assert_eq!(q.replace("/opt/homebrew/opt/tenx/tenx.app/Contents/MacOS/tenx", "/Users/a b/bin/tenx"), p);
        let mut u = unit();
        u.program = "/a&b/tenx".into();
        assert_eq!(launchd_program(&launchd_plist(&u)).as_deref(), Some("/a&b/tenx"));
    }

    #[test]
    fn the_systemd_unit_quotes_what_needs_it() {
        let s = systemd_unit(&unit());
        assert!(s.contains("ExecStart=\"/Users/a b/bin/tenx\" web --port 7070\n"), "{s}");
        assert!(s.contains("Environment=PATH=/opt/homebrew/bin:/usr/bin\n"));
        assert!(s.contains("Restart=always") && s.contains("WantedBy=default.target"));
        assert_eq!(systemd_word("100%"), "\"100%%\"");
    }
}
