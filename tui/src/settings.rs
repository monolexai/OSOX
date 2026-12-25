use crate::selector::Item;
use serde_json::{json, Map, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) struct Spec {
    id: &'static str,
    label: &'static str,
    help: &'static str,
    values: &'static [&'static str],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclaredHost {
    pub name: String,
    pub bin: PathBuf,
    pub sockets: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hosts {
    pub declared: Vec<DeclaredHost>,
    pub default: Option<String>,
}

impl Hosts {
    #[must_use]
    pub fn default_host(&self) -> Option<&DeclaredHost> {
        let name = self.default.as_deref()?;
        self.declared
            .iter()
            .find(|host| host.name == name)
    }

    #[must_use]
    pub fn ordered(&self) -> Vec<&DeclaredHost> {
        let default = self.default_host();
        default
            .into_iter()
            .chain(
                self.declared
                    .iter()
                    .filter(|host| Some(host.name.as_str()) != default.map(|d| d.name.as_str())),
            )
            .collect()
    }

    #[must_use]
    pub fn socket_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for host in &self.declared {
            if let Some(dir) = host.sockets.as_ref() {
                if !dirs.contains(dir) {
                    dirs.push(dir.clone());
                }
            }
        }
        dirs
    }
}

#[must_use]
pub fn hosts() -> Hosts {
    hosts_from(&read())
}

fn hosts_from(data: &Map<String, Value>) -> Hosts {
    let text = |entry: &Value, key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let mut declared: Vec<DeclaredHost> = data
        .get("hosts")
        .and_then(Value::as_object)
        .map(|table| {
            table
                .iter()
                .filter_map(|(name, entry)| {
                    Some(DeclaredHost {
                        name: name.clone(),
                        bin: PathBuf::from(text(entry, "bin")?),
                        sockets: text(entry, "sockets").map(PathBuf::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    declared.sort_by(|left, right| left.name.cmp(&right.name));
    Hosts {
        declared,
        default: data
            .get("defaultHost")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
    }
}

const LANGUAGE_AUTO: &str = "Auto";
const LANGUAGE_ENGLISH: &str = "English";
const LANGUAGE_KOREAN: &str = "한국어";

const SPECS: &[Spec] = &[
    Spec {
        id: "code-theme",
        label: "Code theme",
        help: "Follow the selected theme, or choose a separate syntax palette; updates existing code",
        values: &["theme", "zenburn", "mocha", "latte"],
    },
    Spec {
        id: "display-language",
        label: "Display language",
        help: "English by default. Auto follows the terminal for localized hints and OX news.",
        values: &[LANGUAGE_AUTO, LANGUAGE_ENGLISH, LANGUAGE_KOREAN],
    },
    Spec {
        id: "autocompact",
        label: "Auto-compact",
        help: "Summarize older turns as the conversation approaches the context limit.",
        values: &["true", "false"],
    },
    Spec {
        id: "steering-mode",
        label: "Steering mode",
        help: "While OX is responding, Enter queues guidance. Send one queued message at a time or all together.",
        values: &["one-at-a-time", "all"],
    },
    Spec {
        id: "follow-up-mode",
        label: "Follow-up mode",
        help: "Alt+Enter saves a message for after the current run. Deliver the queue individually or as a group.",
        values: &["one-at-a-time", "all"],
    },
    Spec {
        id: "transport",
        label: "Transport",
        help: "Choose how OX connects when a provider offers several connection methods.",
        values: &["sse", "websocket", "websocket-cached", "auto"],
    },
    Spec {
        id: "http-idle-timeout",
        label: "HTTP idle timeout",
        help: "Set how long OX waits for response headers or the next data chunk. Turn this off for long pauses during local inference.",
        values: &["30 sec", "1 min", "2 min", "5 min", "disabled"],
    },
    Spec {
        id: "skill-commands",
        label: "Skill commands",
        help: "Make each skill available through its own /skill:name shortcut.",
        values: &["true", "false"],
    },
    Spec {
        id: "skills",
        label: "Skills",
        help: "Choose which skills are listed to the model in every request; /skill:name still loads any of them",
        values: &[],
    },
    Spec {
        id: "hide-thinking",
        label: "Hide thinking",
        help: "Keep thinking sections out of the displayed reply.",
        values: &["true", "false"],
    },
    Spec {
        id: "mermaid-rendering",
        label: "Mermaid diagrams",
        help: "Draw Mermaid blocks with terminal characters.",
        values: &["off", "final", "streaming"],
    },
    Spec {
        id: "cache-miss-notices",
        label: "Cache miss notices",
        help: "Report large drops in prompt reuse and the cost of shortening context in the transcript.",
        values: &["true", "false"],
    },
    Spec {
        id: "collapse-changelog",
        label: "Collapse changelog",
        help: "Show a shorter version of the release notes after an update.",
        values: &["true", "false"],
    },
    Spec {
        id: "quiet-startup",
        label: "Quiet startup",
        help: "Skip detailed messages when OX starts.",
        values: &["true", "false"],
    },
    Spec {
        id: "default-project-trust",
        label: "Default project trust",
        help: "Choose how to handle a project when neither an extension nor a saved choice sets its trust level.",
        values: &["Ask", "Always trust", "Never trust"],
    },
    Spec {
        id: "double-escape-action",
        label: "Double-escape action",
        help: "Choose what two presses of Esc do when the input is empty.",
        values: &["tree", "fork", "none"],
    },
    Spec {
        id: "tree-filter-mode",
        label: "Tree filter mode",
        help: "Choose which entries /tree shows when it opens.",
        values: &["default", "no-tools", "user-only", "labeled-only", "all"],
    },
    Spec {
        id: "model-thinking",
        label: "Default thinking level per model",
        help: "Set a starting thinking level for each model you choose.",
        values: &["configure"],
    },
    Spec {
        id: "show-hardware-cursor",
        label: "Show hardware cursor",
        help: "Make the cursor visible. OX tracks its position for input methods even when hidden.",
        values: &["true", "false"],
    },
    Spec {
        id: "editor-padding",
        label: "Editor padding",
        help: "Leave 0 to 3 columns of space on each side of the input.",
        values: &["0", "1", "2", "3"],
    },
    Spec {
        id: "output-padding",
        label: "Output padding",
        help: "Horizontal padding for new output; reopen the session to reflow existing messages",
        values: &["0", "1"],
    },
    Spec {
        id: "tool-output-limit",
        label: "Tool output folding limit",
        help: "Visible output rows before folding tool/command cards. 'all' shows all rows formatted without folding.",
        values: &["5", "10", "20", "50", "all"],
    },
    Spec {
        id: "autocomplete-max-visible",
        label: "Autocomplete max items",
        help: "Show between 3 and 20 suggestions at once.",
        values: &["3", "5", "7", "10", "15", "20"],
    },
    Spec {
        id: "clear-on-shrink",
        label: "Clear on shrink",
        help: "Erase rows left behind by shorter output. Some terminals may flicker.",
        values: &["true", "false"],
    },
    Spec {
        id: "terminal-progress",
        label: "Terminal progress",
        help: "Send progress to the active tab in terminals that support OSC 9;4.",
        values: &["true", "false"],
    },
    Spec {
        id: "fullscreen-scrollbar",
        label: "Fullscreen scrollbar",
        help: "Choose when the scrollbar appears in fullscreen. Other layouts stay unchanged.",
        values: &["auto", "always", "hidden"],
    },
    Spec {
        id: "tui-mode",
        label: "TUI mode",
        help: "sticky keeps a fixed screen with the prompt docked at the bottom; scroll writes the conversation into the terminal's own scrollback (also: ox --inline); inline owns the visible screen and scrolls settled rows into the terminal's scrollback",
        values: &["sticky", "scroll", "inline"],
    },
    Spec {
        id: "zones-reach",
        label: "Zones reach",
        help: "inline mode: visible keeps the side zones beside history on screen; band keeps them beside the work rectangle only",
        values: &["visible", "band"],
    },
    Spec {
        id: "resize-witness",
        label: "Resize witness",
        help: "inline mode: auto asks the terminal for its cursor row once per resize; off assumes it pulled nothing back from scrollback",
        values: &["auto", "off"],
    },
    Spec {
        id: "runtime-row",
        label: "Runtime row",
        help: "Reserve one row above the prompt for notices and the live status; off shows the live status in the footer instead",
        values: &["on", "off"],
    },
    Spec {
        id: "status-line",
        label: "Session status line",
        help: "auto shows available context, model, limits, modes and recorded usage; compact keeps essentials; off leaves command and navigation controls",
        values: &["auto", "compact", "off"],
    },
    Spec {
        id: "jev-status",
        label: "Activity estimate",
        help: "Show 02's activity estimate for the current conversation as one footer segment; it never takes the runtime row. Sends up to 2000 characters of the displayed output to the model picked on the Judges page (TypeSafe Jev until another is picked) once per settled turn state. A model on this computer keeps them here. Turning off keeps the pick and the saved key.",
        values: &["off", "on"],
    },
    Spec {
        id: "jev-connection",
        label: "Judges",
        help: "Which AI judges what: the model behind 02's own activity estimate and OX's auto thinking (pick, test, health, TypeSafe key) and the judges the session on screen runs itself — Codex auto-review, Claude Code auto mode — with where each is configured.",
        values: &["Manage…"],
    },
    Spec {
        id: "status-icons",
        label: "Glyphs",
        help: "One glyph choice for spinners, status icons, notices and cards. Nerd requires a Nerd Font Mono; an unset choice follows an explicit host font vouch.",
        values: &["unicode", "nerd", "ascii"],
    },
    Spec {
        id: "status-animation",
        label: "Status animation",
        help: "Gently breathe the brightness of working session stars; off keeps status marks still",
        values: &["on", "off"],
    },
    Spec {
        id: "fullscreen-copy-on-select",
        label: "Fullscreen copy on select",
        help: "Copy a fullscreen selection as soon as you finish selecting. Turn off to copy with Ctrl+X.",
        values: &["true", "false"],
    },
    Spec {
        id: "fullscreen-exit-output",
        label: "Fullscreen exit output",
        help: "When fullscreen closes, leave the transcript or just the resume command in the terminal.",
        values: &["transcript", "resume-hint"],
    },
    Spec {
        id: "auto-retry",
        label: "Automatic retry",
        help: "Retry transient provider failures. Saved for subsequent launches.",
        values: &["true", "false"],
    },
    Spec {
        id: "stream-fps",
        label: "Streaming paint rate",
        help: "Maximum repaint frames per second; this does not pace or reveal model tokens",
        values: &["30", "60", "20", "10"],
    },
    Spec {
        id: "spinner-interval-ms",
        label: "Spinner animation interval",
        help: "Interval in milliseconds between spinner animation ticks in the work zone",
        values: &["80", "60", "120", "200"],
    },
    Spec {
        id: "scroll-inset",
        label: "Scroll mode host inset",
        help: "Cells the host indents scroll-mode output relative to the alternate screen (Warp blocks: 2); auto detects the host",
        values: &["auto", "0", "1", "2", "3"],
    },
    Spec {
        id: "scroll-mouse",
        label: "Scroll mode mouse",
        help: "Who owns the mouse in scroll mode: host keeps the terminal's own selection, zones gives ox the clicks, drags and the wheel it has on the sticky screen",
        values: &[SCROLL_MOUSE_HOST, SCROLL_MOUSE_ZONES],
    },
    Spec {
        id: "quit",
        label: "Quit",
        help: if cfg!(unix) {
            "Quit closes only the TUI. Stop a runtime explicitly with x and confirmation in the roots list."
        } else {
            "Quit closes the TUI and its owned stdio runtime. Use --session to resume saved history in a new process."
        },
        values: &[QUIT_DETACH],
    },
    Spec {
        id: "unattached-timeout",
        label: "Unattached timeout",
        help: "Minutes a root with no painter attached waits, with no turn in flight, before it ends itself: 30 (default); off leaves it running",
        values: &["off", "15", "30", "60", "240"],
    },
    Spec {
        id: "roots-side",
        label: "Sidebar side",
        help: "Which side zone the sidebar and /watch open in: left (default) or right; applies when a panel opens, never to one that is open",
        values: &[ROOTS_SIDE_LEFT, ROOTS_SIDE_RIGHT],
    },
    Spec {
        id: "roots-panel",
        label: "Sidebar",
        help: "auto opens the sidebar with the session; manual leaves it to /roots",
        values: &[ROOTS_PANEL_AUTO, ROOTS_PANEL_MANUAL],
    },
    Spec {
        id: "roots-folded",
        label: "Sidebar starts",
        help: "open (default) or folded — folded leaves only the reopen mark » on the footer row until it is clicked or the leader's b unfolds the sidebar; on a narrow screen the mark opens the sidebar over the whole screen",
        values: &[ROOTS_FOLDED_OPEN, ROOTS_FOLDED_FOLDED],
    },
    Spec {
        id: "native-detach",
        label: "Native view detach",
        help: "In Native, the prefix twice returns to Chat (IME-safe), and is never forwarded. In Chat, the prefix is the painter's leader: prefix then b / w / n / m / ? (sidebar fold / focus / new / menu / help), prefix twice opens the terminal; ? lists every chord",
        values: &[NATIVE_DETACH_BACKSLASH, NATIVE_DETACH_BRACKET],
    },
    Spec {
        id: "auto-chat",
        label: "Chat on link",
        help: "on (default): a terminal whose runtime links opens Chat automatically; off: stay in TTY until the Chat button or the leader twice",
        values: &[AUTO_CHAT_ON, AUTO_CHAT_OFF],
    },
    Spec {
        id: "notify",
        label: "Notifications",
        help: "When a session not on screen needs you, finished or was interrupted: toast (default) says it on the notice row; terminal also asks the outer terminal to show it (OSC 9); off says nothing",
        values: &[NOTIFY_TOAST, NOTIFY_TERMINAL, NOTIFY_OFF],
    },
    Spec {
        id: "notify-sound",
        label: "Notification sound",
        help: "off (default) is silent; bell rings the outer terminal's bell with each notification",
        values: &[NOTIFY_SOUND_OFF, NOTIFY_SOUND_BELL],
    },
    Spec {
        id: "sidebar-width",
        label: "Sidebar width",
        help: "Cells of the sidebar, 18 to 36 (default 26); a drag on its divider sets it too",
        values: &["26", "24", "28", "32", "36", "18", "20"],
    },
    Spec {
        id: "right-sidebar-width",
        label: "Right sidebar width",
        help: "Cells of the right stream/agents sidebar, 20 to 36 (default 26); a drag on its divider sets it too",
        values: &["26", "24", "28", "32", "36", "20"],
    },
    Spec {
        id: "right-sidebar-mode",
        label: "Right sidebar fold mode",
        help: "active-turn (default) unfolds only the turn visible in Chat; expanded unfolds all turns; compact shows turns only",
        values: &[RIGHT_SIDEBAR_MODE_ACTIVE, RIGHT_SIDEBAR_MODE_EXPANDED, RIGHT_SIDEBAR_MODE_COMPACT],
    },
    Spec {
        id: "sidebar-badge-style",
        label: "Sidebar badge style",
        help: "compact (default) uses 2-cell colored text marks to save title width; padded draws half-block chips around runtime marks",
        values: &[SIDEBAR_BADGE_COMPACT, SIDEBAR_BADGE_PADDED],
    },
    Spec {
        id: "sidebar-single-runtime",
        label: "Sidebar single runtime",
        help: "inline (default) folds single-session runtimes into one row; group shows a runtime heading even for one session",
        values: &[SIDEBAR_SINGLE_RUNTIME_INLINE, SIDEBAR_SINGLE_RUNTIME_GROUP],
    },
    Spec {
        id: "sidebar-empty-memo",
        label: "Sidebar empty memo",
        help: "hide (default) omits blank memo rows; show displays empty memo placeholders",
        values: &[SIDEBAR_EMPTY_MEMO_HIDE, SIDEBAR_EMPTY_MEMO_SHOW],
    },
    Spec {
        id: "sidebar-scrollbar",
        label: "Sidebar scrollbar",
        help: "auto (default) shows a 1-cell proportional scrollbar when the sidebar overflows; off hides it",
        values: &[SIDEBAR_SCROLLBAR_AUTO, SIDEBAR_SCROLLBAR_OFF],
    },
    Spec {
        id: "sidebar-folder-colors",
        label: "Sidebar folder colors",
        help: "Folders take a warm color beside the open conversation and a cool one far from it. fade (default): every folder ends close to the text color; steps: a quarter less color with each row; names: folder names only; all: names and titles; off: one color",
        values: &[SIDEBAR_FOLDER_COLORS_FADE, SIDEBAR_FOLDER_COLORS_STEPS, SIDEBAR_FOLDER_COLORS_NAMES, SIDEBAR_FOLDER_COLORS_ALL, SIDEBAR_FOLDER_COLORS_OFF],
    },
    Spec {
        id: "theme",
        label: "Theme",
        help: "Preview a built-in, bundled or user theme; Enter saves locally and Esc cancels",
        values: &[],
    },
    Spec {
        id: "shell-mode",
        label: "Shell mode",
        help: "How a new terminal's shell starts: auto (the host's way, a login shell), login or non_login; the shell is terminal.defaultShell in settings.json",
        values: &["auto", "login", "non_login"],
    },
    Spec {
        id: "new-terminal-cwd",
        label: "New terminal directory",
        help: "Where a new terminal starts: follow (the terminal on screen), home, current (this program's directory), or a path set as terminal.newCwd in settings.json",
        values: &["follow", "home", "current"],
    },
    Spec {
        id: "sidebar-left-gap",
        label: "Sidebar left gap",
        help: "on (default): one blank cell between the terminal's left edge and the sidebar's rows; off: the rows start at the edge. The cell before the divider is always blank",
        values: &[SIDEBAR_LEFT_GAP_ON, SIDEBAR_LEFT_GAP_OFF],
    },
    Spec {
        id: "classic-layout",
        label: "Classic layout",
        help: "off (default): the Work layout can be turned on from the menu, ctrl+\\ g or a row, and several terminals can stand side by side; on: one session at a time, as before, and nothing of the Work layout is read or offered",
        values: &[CLASSIC_LAYOUT_OFF, CLASSIC_LAYOUT_ON],
    },
    Spec {
        id: "color-depth", label: "Color palette",
        help: "Automatic, truecolor, 256 colors, 16 colors, or plain text for this native surface",
        values: &["auto", "256", "truecolor", "16", "plain"],
    },
    Spec {
        id: "output-view", label: "Tool output view",
        help: "Read recognized execution output or inspect original text. Format is a separate setting.",
        values: &["reading", "original"],
    },
    Spec {
        id: "output-format", label: "Tool output format",
        help: "Detect structured output automatically, keep plain text, or choose a language. Copy preserves the source.",
        values: &["auto", "plain", "json", "yaml", "toml", "xml", "rust", "python", "typescript", "diff"],
    },
    Spec {
        id: "workzone-separator", label: "Workzone separator",
        help: "A line above the workzone: center ─ (default), context usage, or off.",
        values: &["center", "context", "off"],
    },
    Spec {
        id: "composer-background", label: "Prompt background",
        help: "theme keeps your theme's input background (default); subtle adds a gentle surface; none uses the terminal background.",
        values: &["theme", "subtle", "none"],
    },
    Spec {
        id: "math-rendering", label: "Math notation",
        help: "Render LaTeX math ($…$, $$…$$, \\(…\\), \\[…\\]) as Unicode notation; off keeps it as written",
        values: &["true", "false"],
    },
    Spec { id:"appearance-inspect",label:"Inspect appearance",help:"Effective colors, source fields and output projection",values:&[] },
    Spec { id:"appearance-reload",label:"Reload appearance",help:"Read the current files again; invalid input retains the last valid appearance",values:&[] },
    Spec { id:"appearance-colors",label:"Colors",help:"Inspect role overrides and the exact file fields that define them",values:&[] },
    Spec { id:"appearance-runtime-colors",label:"Runtime colors",help:"Inspect the shared badge pair, source and contrast for each runtime id",values:&[] },
    Spec { id:"appearance-navigation",label:"New order",help:"Edit source-owned stable placement ranks; blank restores the default",values:&[] },
    Spec { id:"new-compact",label:"Compact New",help:"Recent keeps Shell/Live/recent priority; configured takes the configured full order",values:&["recent","configured"] },
    Spec { id:"card-design", label:"Card design", help:"Preview installed or saved card designs; Enter saves only a ready preview; F2 compares identical frozen facts", values:&[] },
    Spec { id:"appearance-workzone-packs",label:"Workzone packs",help:"Choose a compact or browser layout; Enter saves the exact pack and Esc cancels",values:&[] },
    Spec { id:"appearance-composer-packs",label:"Composer packs",help:"Preview input appearance and key defaults; Enter saves and Esc keeps the current composer",values:&[] },
    Spec { id:"presentation-packs",label:"Packs",help:"Browse and install card and Workzone packs; preview and apply independently",values:&[] },
    Spec { id:"sidebar-machines",label:"Sidebar machines",
        help:"auto (default): the arrangement's name first, then the account's machines around the sessions of the one on screen; off: the sessions alone, machines only in the Machines menu",
        values:&[SIDEBAR_MACHINES_AUTO,SIDEBAR_MACHINES_OFF] },
    Spec { id:"sidebar-machines-view",label:"Sidebar arrangement",
        help:"machine (default): each machine and what is on it; project: work under the project its folder is in; tag: work under the tags of its workspace (where the product keeps tags). v in the sidebar changes it",
        values:&[SIDEBAR_MACHINES_VIEW_MACHINE,SIDEBAR_MACHINES_VIEW_PROJECT,SIDEBAR_MACHINES_VIEW_TAG] },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMode {
    Auto,
    Login,
    NonLogin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewCwd {
    Follow,
    Home,
    Current,
    Path(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSettings {
    pub default_shell: Option<String>,
    pub shell_mode: ShellMode,
    pub new_cwd: NewCwd,
    pub problem: Option<String>,
}

#[must_use]
pub fn terminal_settings() -> TerminalSettings {
    terminal_settings_from(&read())
}

fn terminal_table(data: &Map<String, Value>) -> Option<&Map<String, Value>> {
    data.get("terminal").and_then(Value::as_object)
}

fn terminal_text<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    terminal_table(data)?.get(key)?.as_str().map(str::trim).filter(|value| !value.is_empty())
}

fn terminal_settings_from(data: &Map<String, Value>) -> TerminalSettings {
    let mut problems = Vec::new();
    let shell_mode = match terminal_text(data, "shellMode") {
        None | Some("auto") => ShellMode::Auto,
        Some("login") => ShellMode::Login,
        Some("non_login") => ShellMode::NonLogin,
        Some(other) => {
            problems.push(format!("terminal.shellMode \"{other}\" is none of auto, login, non_login: auto is used"));
            ShellMode::Auto
        }
    };
    let new_cwd = match terminal_text(data, "newCwd") {
        None | Some("follow") => NewCwd::Follow,
        Some("home") => NewCwd::Home,
        Some("current") => NewCwd::Current,
        Some(path) => NewCwd::Path(match path.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => crate::home::directory()
                .map_or_else(|| PathBuf::from(path), |home| home.join(rest.trim_start_matches('/'))),
            _ => PathBuf::from(path),
        }),
    };
    TerminalSettings {
        default_shell: terminal_text(data, "defaultShell").map(str::to_owned),
        shell_mode,
        new_cwd,
        problem: (!problems.is_empty()).then(|| problems.join("; ")),
    }
}

fn set_terminal_text(data: &mut Map<String, Value>, key: &str, value: &str) {
    let table = data.entry("terminal").or_insert_with(|| json!({}));
    if !table.is_object() {
        *table = json!({});
    }
    if let Some(table) = table.as_object_mut() {
        table.insert(key.into(), json!(value));
    }
}

fn theme_from(data: &Map<String, Value>) -> String {
    data.get("theme")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("terminal")
        .to_owned()
}

#[must_use]
pub(crate) fn themes_dir() -> PathBuf {
    settings_path().with_file_name("themes")
}

fn values_of(spec: &Spec) -> Vec<String> {
    if spec.id == "theme" {
        return crate::theme::names();
    }
    spec.values.iter().map(|value| (*value).to_string()).collect()
}

pub(crate) const SIDEBAR_WIDTH_DEFAULT: usize = 26;
pub(crate) const SIDEBAR_WIDTH_MIN: usize = 18;
pub(crate) const SIDEBAR_WIDTH_MAX: usize = 36;
const _: () = assert!(SIDEBAR_WIDTH_MAX <= crate::term::ZONE_WIDEST);

pub(crate) const RIGHT_SIDEBAR_WIDTH_DEFAULT: usize = 26;
pub(crate) const RIGHT_SIDEBAR_WIDTH_MIN: usize = 20;
pub(crate) const RIGHT_SIDEBAR_WIDTH_MAX: usize = 36;
const _: () = assert!(RIGHT_SIDEBAR_WIDTH_MAX <= crate::term::ZONE_WIDEST);

pub(crate) const RIGHT_SIDEBAR_MODE_ACTIVE: &str = "active-turn";
pub(crate) const RIGHT_SIDEBAR_MODE_EXPANDED: &str = "expanded";
pub(crate) const RIGHT_SIDEBAR_MODE_COMPACT: &str = "compact";

pub(crate) const SIDEBAR_BADGE_PADDED: &str = "padded";
pub(crate) const SIDEBAR_BADGE_COMPACT: &str = "compact";
pub(crate) const SIDEBAR_SINGLE_RUNTIME_GROUP: &str = "group";
pub(crate) const SIDEBAR_SINGLE_RUNTIME_INLINE: &str = "inline";
pub(crate) const SIDEBAR_EMPTY_MEMO_SHOW: &str = "show";
pub(crate) const SIDEBAR_EMPTY_MEMO_HIDE: &str = "hide";
pub(crate) const SIDEBAR_SCROLLBAR_AUTO: &str = "auto";
pub(crate) const SIDEBAR_SCROLLBAR_OFF: &str = "off";
pub(crate) const SIDEBAR_FOLDER_COLORS_ALL: &str = "all";
pub(crate) const SIDEBAR_FOLDER_COLORS_NAMES: &str = "names";
pub(crate) const SIDEBAR_FOLDER_COLORS_FADE: &str = "fade";
pub(crate) const SIDEBAR_FOLDER_COLORS_STEPS: &str = "steps";
pub(crate) const SIDEBAR_FOLDER_COLORS_OFF: &str = "off";

#[must_use]
pub(crate) fn right_sidebar_width() -> usize {
    right_sidebar_width_from(&read())
}

fn right_sidebar_width_from(data: &Map<String, Value>) -> usize {
    data.get("rightSidebarWidth")
        .and_then(Value::as_u64)
        .and_then(|width| usize::try_from(width).ok())
        .map_or(RIGHT_SIDEBAR_WIDTH_DEFAULT, |width| width.clamp(RIGHT_SIDEBAR_WIDTH_MIN, RIGHT_SIDEBAR_WIDTH_MAX))
}

pub(crate) fn set_right_sidebar_width(width: usize) -> Result<(), String> {
    update(|data| {
        data.insert("rightSidebarWidth".into(), json!(width.clamp(RIGHT_SIDEBAR_WIDTH_MIN, RIGHT_SIDEBAR_WIDTH_MAX)));
        Ok(())
    })
}

#[must_use]
pub(crate) fn right_sidebar_mode() -> String {
    right_sidebar_mode_from(&read())
}

fn right_sidebar_mode_from(data: &Map<String, Value>) -> String {
    match data.get("rightSidebarMode").and_then(Value::as_str) {
        Some(RIGHT_SIDEBAR_MODE_EXPANDED) => RIGHT_SIDEBAR_MODE_EXPANDED.into(),
        Some(RIGHT_SIDEBAR_MODE_COMPACT) => RIGHT_SIDEBAR_MODE_COMPACT.into(),
        _ => RIGHT_SIDEBAR_MODE_ACTIVE.into(),
    }
}

#[must_use]
pub(crate) fn sidebar_compact_badge() -> bool {
    sidebar_badge_style_from(&read()) == SIDEBAR_BADGE_COMPACT
}

fn sidebar_badge_style_from(data: &Map<String, Value>) -> &'static str {
    match data.get("sidebarBadgeStyle").and_then(Value::as_str) {
        Some(SIDEBAR_BADGE_PADDED) => SIDEBAR_BADGE_PADDED,
        _ => SIDEBAR_BADGE_COMPACT,
    }
}

#[must_use]
pub(crate) fn sidebar_inline_single_runtime() -> bool {
    sidebar_single_runtime_from(&read()) == SIDEBAR_SINGLE_RUNTIME_INLINE
}

fn sidebar_single_runtime_from(data: &Map<String, Value>) -> &'static str {
    match data.get("sidebarSingleRuntime").and_then(Value::as_str) {
        Some(SIDEBAR_SINGLE_RUNTIME_GROUP) => SIDEBAR_SINGLE_RUNTIME_GROUP,
        _ => SIDEBAR_SINGLE_RUNTIME_INLINE,
    }
}

#[must_use]
pub(crate) fn sidebar_hide_empty_memo() -> bool {
    sidebar_empty_memo_from(&read()) == SIDEBAR_EMPTY_MEMO_HIDE
}

fn sidebar_empty_memo_from(data: &Map<String, Value>) -> &'static str {
    match data.get("sidebarEmptyMemo").and_then(Value::as_str) {
        Some(SIDEBAR_EMPTY_MEMO_SHOW) => SIDEBAR_EMPTY_MEMO_SHOW,
        _ => SIDEBAR_EMPTY_MEMO_HIDE,
    }
}

#[must_use]
pub(crate) fn sidebar_scrollbar() -> bool {
    sidebar_scrollbar_from(&read()) == SIDEBAR_SCROLLBAR_AUTO
}

fn sidebar_scrollbar_from(data: &Map<String, Value>) -> &'static str {
    match data.get("sidebarScrollbar").and_then(Value::as_str) {
        Some(SIDEBAR_SCROLLBAR_OFF) => SIDEBAR_SCROLLBAR_OFF,
        _ => SIDEBAR_SCROLLBAR_AUTO,
    }
}

#[must_use]
pub(crate) fn sidebar_folder_colors() -> &'static str {
    sidebar_folder_colors_from(&read())
}

fn sidebar_folder_colors_from(data: &Map<String, Value>) -> &'static str {
    match data.get("sidebarFolderColors").and_then(Value::as_str) {
        Some(SIDEBAR_FOLDER_COLORS_STEPS) => SIDEBAR_FOLDER_COLORS_STEPS,
        Some(SIDEBAR_FOLDER_COLORS_NAMES) => SIDEBAR_FOLDER_COLORS_NAMES,
        Some(SIDEBAR_FOLDER_COLORS_ALL) => SIDEBAR_FOLDER_COLORS_ALL,
        Some(SIDEBAR_FOLDER_COLORS_OFF) => SIDEBAR_FOLDER_COLORS_OFF,
        _ => SIDEBAR_FOLDER_COLORS_FADE,
    }
}

#[must_use]
pub(crate) fn sidebar_width() -> usize {
    sidebar_width_from(&read())
}

fn sidebar_width_from(data: &Map<String, Value>) -> usize {
    data.get("sidebarWidth")
        .and_then(Value::as_u64)
        .and_then(|width| usize::try_from(width).ok())
        .map_or(SIDEBAR_WIDTH_DEFAULT, |width| width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX))
}

pub(crate) fn set_sidebar_width(width: usize) -> Result<(), String> {
    update(|data| {
        data.insert("sidebarWidth".into(), json!(width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)));
        Ok(())
    })
}

pub(crate) const SIDEBAR_LEFT_GAP_OFF: &str = "off";
pub(crate) const SIDEBAR_LEFT_GAP_ON: &str = "on";

#[must_use]
pub(crate) fn sidebar_left_gap() -> bool {
    sidebar_left_gap_from(&read())
}

fn sidebar_left_gap_from(data: &Map<String, Value>) -> bool {
    data.get("sidebarLeftGap").and_then(Value::as_bool).unwrap_or(true)
}

pub(crate) const CLASSIC_LAYOUT_OFF: &str = "off";
pub(crate) const CLASSIC_LAYOUT_ON: &str = "on";

#[must_use]
#[cfg_attr(not(feature = "work-model"), allow(dead_code))]
pub(crate) fn classic_layout() -> bool {
    classic_layout_from(&read())
}

#[cfg_attr(not(feature = "work-model"), allow(dead_code))]
pub(crate) fn layout_spread() -> bool {
    read().get("layoutSpread").and_then(Value::as_bool).unwrap_or(false)
}

#[cfg_attr(not(feature = "work-model"), allow(dead_code))]
pub(crate) fn set_layout_spread(spread: bool) -> Result<(), String> {
    update(|data| {
        if spread {
            data.insert("layoutSpread".into(), json!(true));
        } else {
            data.remove("layoutSpread");
        }
        Ok(())
    })
}

fn classic_layout_from(data: &Map<String, Value>) -> bool {
    data.get("classicLayout").and_then(Value::as_bool).unwrap_or(false)
}

const PASSTHROUGH_WORDS: &str =
    "rightClickPassthroughModifier must be empty, off, none, disabled, ctrl/control, alt/option, cmd/command/super, meta, hyper, or a + separated combination without shift";

pub(crate) fn right_click_passthrough_modifier() -> Result<Option<lib_terminal_io::event::KeyModifiers>, String> {
    match read().get("rightClickPassthroughModifier") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => parse_passthrough_modifier(value),
        Some(_) => Err(PASSTHROUGH_WORDS.to_owned()),
    }
}

fn parse_passthrough_modifier(value: &str) -> Result<Option<lib_terminal_io::event::KeyModifiers>, String> {
    use lib_terminal_io::event::KeyModifiers;
    let trimmed = value.trim();
    if trimmed.is_empty() || ["off", "none", "disabled"].iter().any(|off| trimmed.eq_ignore_ascii_case(off)) {
        return Ok(None);
    }
    let mut modifiers = KeyModifiers::empty();
    for token in trimmed.split('+') {
        modifiers |= match token.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => KeyModifiers::CONTROL,
            "alt" | "option" => KeyModifiers::ALT,
            "cmd" | "command" | "super" => KeyModifiers::SUPER,
            "meta" => KeyModifiers::META,
            "hyper" => KeyModifiers::HYPER,
            "shift" => KeyModifiers::SHIFT,
            _ => return Err(PASSTHROUGH_WORDS.to_owned()),
        };
    }
    Ok(Some(modifiers))
}

pub const NOTIFY_TOAST: &str = "toast";
pub const NOTIFY_TERMINAL: &str = "terminal";
pub const NOTIFY_OFF: &str = "off";
pub const NOTIFY_SOUND_OFF: &str = "off";
pub const NOTIFY_SOUND_BELL: &str = "bell";

#[must_use]
pub(crate) fn notify() -> crate::notify::Delivery {
    let shown = SPECS
        .iter()
        .find(|spec| spec.id == "notify")
        .map_or_else(|| NOTIFY_TOAST.to_string(), |spec| current_display(&read(), spec));
    match shown.as_str() {
        NOTIFY_TERMINAL => crate::notify::Delivery::Terminal,
        NOTIFY_OFF => crate::notify::Delivery::Off,
        _ => crate::notify::Delivery::Toast,
    }
}

#[must_use]
pub(crate) fn notify_bell() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "notify-sound")
        .is_some_and(|spec| current_display(&read(), spec) == NOTIFY_SOUND_BELL)
}

pub const AUTO_CHAT_ON: &str = "on";
pub const AUTO_CHAT_OFF: &str = "off";

pub const SCROLL_MOUSE_HOST: &str = "host";
pub const SCROLL_MOUSE_ZONES: &str = "zones";

#[must_use]
pub fn scroll_mouse_zones() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "scroll-mouse")
        .is_some_and(|spec| current_display(&read(), spec) == SCROLL_MOUSE_ZONES)
}

pub const QUIT_DETACH: &str = "detach";
pub const ROOTS_SIDE_LEFT: &str = "left";
pub const ROOTS_SIDE_RIGHT: &str = "right";
pub const ROOTS_PANEL_AUTO: &str = "auto";
pub const ROOTS_PANEL_MANUAL: &str = "manual";
pub const ROOTS_FOLDED_OPEN: &str = "open";
pub const ROOTS_FOLDED_FOLDED: &str = "folded";

pub const NATIVE_DETACH_BACKSLASH: &str = "ctrl-\\ d";
pub const NATIVE_DETACH_BRACKET: &str = "ctrl-] d";

pub fn items() -> Vec<Item> {
    items_from(SPECS.iter())
}

fn items_from<'a>(specs: impl Iterator<Item = &'a Spec>) -> Vec<Item> {
    let data = read();
    specs
        .map(|spec| Item {
            value: spec.id.into(),
            label: spec.label.into(),
            description: saved_display(&data, spec),
            choices: values_of(spec),
            help: spec.help.into(),
            ..Default::default()
        })
        .collect()
}

pub fn dump_lines() -> Vec<String> {
    use crate::{
        paint,
        palette::{self, Style},
        selector::presentation,
    };
    let rows = items();
    let col_w = rows
        .iter()
        .map(|item| paint::cells(&item.label))
        .max()
        .unwrap_or(12)
        .min(34);
    let gap = crate::glyphs::pick(" │ ", " │ ", " | ");
    let coloured = palette::colour_allowed();
    let theme = crate::theme::current();
    rows.into_iter()
        .map(|item| {
            let label = presentation::pad_cell(&item.label, col_w);
            if coloured {
                format!(
                    "{}{}{}",
                    palette::styled(&label, Style::Normal),
                    palette::styled(gap, Style::Border),
                    presentation::paint_value(&item.description, None, false, true, &theme),
                )
            } else {
                format!("{label}{gap}{}", item.description)
            }
        })
        .collect()
}

pub(crate) fn display_language() -> Option<&'static str> {
    display_language_from(&read())
}

fn display_language_from(data: &Map<String, Value>) -> Option<&'static str> {
    match data.get("displayLanguage").and_then(Value::as_str) {
        Some("auto") => None,
        Some("ko") => Some("ko"),
        _ => Some("en"),
    }
}

pub(crate) fn code_theme() -> crate::ui::syntax::CodeTheme {
    if let Some(theme) = crate::theme::code_theme() { return theme; }
    match read().get("codeTheme").and_then(Value::as_str) {
        Some("mocha") => crate::ui::syntax::CodeTheme::Mocha,
        Some("latte") => crate::ui::syntax::CodeTheme::Latte,
        Some("zenburn") => crate::ui::syntax::CodeTheme::Zenburn,
        _ => crate::theme::syntax_palette().map(crate::ui::syntax::CodeTheme::Palette)
            .unwrap_or(crate::ui::syntax::CodeTheme::Zenburn),
    }
}

pub(crate) fn output_view() -> String {
    SPECS.iter().find(|spec| spec.id == "output-view")
        .map_or_else(|| "reading".into(), |spec| current_display(&read(), spec))
}

pub(crate) fn output_format() -> String {
    SPECS.iter().find(|spec| spec.id == "output-format")
        .map_or_else(|| "auto".into(), |spec| current_display(&read(), spec))
}

pub fn enabled_models() -> Option<Vec<String>> {
    read()
        .get("enabledModels")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
}

pub fn set_enabled_models(ids: Option<&[String]>) -> Result<(), String> {
    update(|data| {
        match ids {
            None => { data.remove("enabledModels"); }
            Some(list) => { data.insert("enabledModels".into(), json!(list)); }
        }
        Ok(())
    })
}

pub fn set_display(id: &str, display: &str) -> Result<(), String> {
    let spec = spec(id)?;
    if id == "theme" { return crate::theme::save_selection(display); }
    if id == "color-depth" { return crate::theme::save_depth(display); }
    if id == "new-compact" {return crate::theme::save_compact(display);}
    update(|data| write_display(data, spec, display))
}

fn spec(id: &str) -> Result<&'static Spec, String> {
    SPECS
        .iter()
        .find(|spec| spec.id == id)
        .ok_or_else(|| format!("unknown setting {id}"))
}

pub fn mermaid_mode() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "mermaid-rendering")
        .map_or_else(|| "streaming".into(), |spec| current_display(&read(), spec))
}

#[must_use]
pub fn output_pad() -> usize {
    let raw = SPECS
        .iter()
        .find(|spec| spec.id == "output-padding")
        .map_or_else(|| "0".to_string(), |spec| current_display(&read(), spec));
    raw.parse::<usize>().unwrap_or(0).min(1)
}

pub fn scroll_inset() -> Option<usize> {
    read().get("scrollInset").and_then(Value::as_u64).map(|n| usize::try_from(n.min(3)).unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolOutputLimit {
    Rows(usize),
    All,
}

impl Default for ToolOutputLimit {
    fn default() -> Self {
        Self::Rows(5)
    }
}

#[must_use]
pub fn tool_output_limit() -> ToolOutputLimit {
    let raw = SPECS
        .iter()
        .find(|spec| spec.id == "tool-output-limit")
        .map_or_else(|| "5".to_string(), |spec| current_display(&read(), spec));
    match raw.as_str() {
        "all" => ToolOutputLimit::All,
        s => ToolOutputLimit::Rows(s.parse::<usize>().unwrap_or(5)),
    }
}

#[must_use]
pub fn fullscreen_exit_output() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "fullscreen-exit-output")
        .map_or_else(|| "transcript".into(), |spec| current_display(&read(), spec))
}

pub fn roots_side() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "roots-side")
        .map_or_else(|| ROOTS_SIDE_LEFT.to_string(), |spec| current_display(&read(), spec))
}

#[must_use]
pub fn roots_folded() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "roots-folded")
        .is_some_and(|spec| current_display(&read(), spec) == ROOTS_FOLDED_FOLDED)
}

#[must_use]
pub(crate) fn keys() -> Option<Value> {
    read().get("keys").cloned()
}

pub(crate) fn keybindings_shared_path() -> PathBuf {
    settings_path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("keybindings.shared.json")
}

pub(crate) fn keybindings_local_path() -> PathBuf {
    settings_path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("keybindings.json")
}

pub(crate) fn leader_with_keys(keys: &Value) -> crate::term::leader::Leader {
    crate::term::leader::Leader::from_layers(
        raw_native_detach().as_deref(),
        Some(keys),
        Some(&keybindings_shared_path()),
        Some(&keybindings_local_path()),
    )
}

pub(crate) fn keys_with(keys: Option<&Value>, action: &str, key: &str) -> Value {
    let mut table = keys.and_then(Value::as_object).cloned().unwrap_or_default();
    let mut list: Vec<Value> = match table.get(action) {
        Some(Value::String(text)) if !text.trim().is_empty() => vec![json!(text)],
        Some(Value::Array(items)) => items.clone(),
        Some(_) => Vec::new(),
        None => crate::keymap::ACTIONS
            .iter()
            .find(|(name, _)| *name == action)
            .map(|(_, keys)| keys.iter().map(|key| json!(key)).collect())
            .unwrap_or_default(),
    };
    if !list.iter().any(|item| item.as_str() == Some(key)) {
        list.push(json!(key));
    }
    table.insert(action.to_owned(), Value::Array(list));
    Value::Object(table)
}

pub(crate) fn add_key(action: &str, key: &str) -> Result<(), String> {
    update(|data| {
        let keys = keys_with(data.get("keys"), action, key);
        data.insert("keys".into(), keys);
        Ok(())
    })
}

fn raw_native_detach() -> Option<String> {
    read()
        .get("nativeDetach")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

#[must_use]
pub(crate) fn leader() -> crate::term::leader::Leader {
    let shared = keybindings_shared_path();
    let local = keybindings_local_path();
    crate::term::leader::Leader::from_layers(
        raw_native_detach().as_deref(),
        keys().as_ref(),
        Some(&shared),
        Some(&local),
    )
}

#[must_use]
pub(crate) fn keybindings_report() -> crate::keymap::KeybindingsReport {
    let l = leader();
    let resolved = l.resolved();
    crate::keymap::KeybindingsReport {
        schema: lib_keybinding::KEYBINDING_SCHEMA_V1.to_owned(),
        leader: l.label().to_owned(),
        preset: resolved.preset.clone(),
        binding_count: resolved.bindings.len(),
        mode_count: resolved.modes.len(),
        command_count: l.commands().len(),
        layers: l.layers().to_vec(),
        diagnostics: l.key_diagnostics().to_vec(),
    }
}

#[must_use]
pub fn auto_chat() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "auto-chat")
        .is_some_and(|spec| current_display(&read(), spec) == AUTO_CHAT_ON)
}

#[must_use]
pub fn roots_panel_auto() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "roots-panel")
        .is_none_or(|spec| current_display(&read(), spec) == ROOTS_PANEL_AUTO)
}

pub fn zones_reach() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "zones-reach")
        .map_or_else(|| "visible".to_string(), |spec| current_display(&read(), spec))
}

pub fn resize_witness() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "resize-witness")
        .map_or_else(|| "auto".to_string(), |spec| current_display(&read(), spec))
}

pub fn tui_mode() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "tui-mode")
        .map_or_else(|| "sticky".to_string(), |spec| current_display(&read(), spec))
}

#[must_use]
pub fn stream_gate_duration() -> std::time::Duration {
    let fps = SPECS
        .iter()
        .find(|spec| spec.id == "stream-fps")
        .map(|spec| current_display(&read(), spec))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(1, 120);
    std::time::Duration::from_millis(1000 / fps)
}

#[must_use]
pub fn spinner_interval() -> std::time::Duration {
    let ms = SPECS
        .iter()
        .find(|spec| spec.id == "spinner-interval-ms")
        .map(|spec| current_display(&read(), spec))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(80)
        .clamp(20, 1000);
    std::time::Duration::from_millis(ms)
}

pub fn status_animation() -> bool {
    read().get("statusAnimation").and_then(Value::as_bool).unwrap_or(true)
}

pub fn runtime_row() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "runtime-row")
        .is_none_or(|spec| current_display(&read(), spec) == "on")
}

pub(crate) fn composer_notes() -> Vec<String> {
    command_from(&read(), "composerNotes")
}

fn command_from(data: &Map<String, Value>, key: &str) -> Vec<String> {
    match data.get(key) {
        Some(Value::String(command)) if !command.trim().is_empty() => vec![command.trim().to_owned()],
        Some(Value::Array(parts)) => parts.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn set_composer_notes(on: bool) -> Result<(), String> {
    update(|data| {
        if !on {
            data.remove("composerNotes");
        } else if command_from(data, "composerNotes").is_empty() {
            data.insert("composerNotes".into(), json!(["monocues"]));
        }
        Ok(())
    })
}

pub(crate) fn status_line() -> crate::statusline::Mode {
    match read().get("statusLine").and_then(Value::as_str) {
        Some("compact") => crate::statusline::Mode::Compact,
        Some("off") => crate::statusline::Mode::Off,
        _ => crate::statusline::Mode::Auto,
    }
}

pub(crate) const SIDEBAR_MACHINES_AUTO: &str = "auto";
pub(crate) const SIDEBAR_MACHINES_OFF: &str = "off";

pub(crate) fn sidebar_machines() -> bool {
    read().get("sidebarMachines").and_then(Value::as_str) != Some(SIDEBAR_MACHINES_OFF)
}

pub(crate) const SIDEBAR_MACHINES_VIEW_MACHINE: &str = "machine";
pub(crate) const SIDEBAR_MACHINES_VIEW_TAG: &str = "tag";
pub(crate) const SIDEBAR_MACHINES_VIEW_PROJECT: &str = "project";

pub(crate) fn sidebar_machines_view() -> String {
    sidebar_machines_view_from(&read())
}

fn sidebar_machines_view_from(data: &Map<String, Value>) -> String {
    match data.get("sidebarMachinesView").and_then(Value::as_str) {
        Some(SIDEBAR_MACHINES_VIEW_TAG) => SIDEBAR_MACHINES_VIEW_TAG,
        Some(SIDEBAR_MACHINES_VIEW_PROJECT) => SIDEBAR_MACHINES_VIEW_PROJECT,
        _ => SIDEBAR_MACHINES_VIEW_MACHINE,
    }.to_owned()
}

pub(crate) fn set_sidebar_machines_view(view: &str) -> Result<(), String> {
    update(|data| {
        write_sidebar_machines_view(data, view);
        Ok(())
    })
}

fn write_sidebar_machines_view(data: &mut Map<String, Value>, view: &str) {
    if view == SIDEBAR_MACHINES_VIEW_TAG || view == SIDEBAR_MACHINES_VIEW_PROJECT { data.insert("sidebarMachinesView".into(), json!(view)); }
    else { data.remove("sidebarMachinesView"); }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkzoneSeparator { Center, Context, Off }

pub(crate) fn workzone_separator() -> WorkzoneSeparator {
    match read().get("workzoneSeparator").and_then(Value::as_str) {
        Some("context") => WorkzoneSeparator::Context,
        Some("off") => WorkzoneSeparator::Off,
        _ => WorkzoneSeparator::Center,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComposerBackground {
    Theme,
    Subtle,
    None,
}

pub fn jev_status() -> bool {
    read().get("jevStatus").and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn judge_model() -> String {
    read().get("judgeModel").and_then(Value::as_str).filter(|name| name.contains('/')).map_or_else(|| format!("typesafe/{}", ox_status::MODEL), str::to_owned)
}

pub(crate) fn set_judge_model(name: &str) -> Result<(), String> {
    update(|data| {
        data.insert("judgeModel".into(), json!(name));
        Ok(())
    })
}

pub(crate) fn status_plugin() -> Vec<String> {
    command_from(&read(), "statusPlugin")
}

pub fn nerd_status_icons() -> bool {
    glyph_preference().unwrap_or(crate::glyphs::mode())==crate::glyphs::Mode::Nerd
}

pub(crate) fn glyph_preference()->Option<crate::glyphs::Mode> {glyph_preference_in(&read())}
fn glyph_preference_in(data:&Map<String,Value>)->Option<crate::glyphs::Mode> {
    data.get("glyphs").or_else(||data.get("statusIcons")).and_then(Value::as_str).and_then(crate::glyphs::Mode::parse)
}

pub fn copy_on_select() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "fullscreen-copy-on-select")
        .is_none_or(|spec| current_display(&read(), spec) == "true")
}

pub fn math_rendering() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "math-rendering")
        .is_none_or(|spec| current_display(&read(), spec) == "true")
}

pub fn hide_thinking() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "hide-thinking")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

pub fn show_cache_miss_notices() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "cache-miss-notices")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

pub fn quiet_startup() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "quiet-startup")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

pub fn collapse_changelog() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "collapse-changelog")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

#[must_use]
pub fn last_changelog_version() -> Option<String> {
    read()
        .get("lastChangelogVersion")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

pub fn set_last_changelog_version(version: &str) -> Result<(), String> {
    update(|data| {
        data.insert("lastChangelogVersion".into(), json!(version));
        Ok(())
    })
}

#[must_use]
pub fn external_editor() -> Option<String> {
    read()
        .get("externalEditor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[must_use]
pub fn double_escape_action() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "double-escape-action")
        .map_or_else(|| "tree".into(), |spec| current_display(&read(), spec))
}

#[must_use]
pub fn tree_filter_mode() -> String {
    SPECS
        .iter()
        .find(|spec| spec.id == "tree-filter-mode")
        .map_or_else(|| "default".into(), |spec| current_display(&read(), spec))
}

#[must_use]
pub fn editor_pad() -> usize {
    let raw = SPECS
        .iter()
        .find(|spec| spec.id == "editor-padding")
        .map_or_else(|| "0".to_string(), |spec| current_display(&read(), spec));
    raw.parse::<usize>().unwrap_or(0).min(3)
}

#[must_use]
pub fn show_hardware_cursor() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "show-hardware-cursor")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

#[must_use]
pub fn clear_on_shrink() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "clear-on-shrink")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

#[must_use]
pub fn show_terminal_progress() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "terminal-progress")
        .is_some_and(|spec| current_display(&read(), spec) == "true")
}

#[must_use]
pub fn skill_commands() -> bool {
    SPECS
        .iter()
        .find(|spec| spec.id == "skill-commands")
        .is_none_or(|spec| current_display(&read(), spec) == "true")
}

#[must_use]
pub fn autocomplete_max_visible() -> usize {
    let raw = SPECS
        .iter()
        .find(|spec| spec.id == "autocomplete-max-visible")
        .map_or_else(|| "5".to_string(), |spec| current_display(&read(), spec));
    raw.parse::<usize>().unwrap_or(5).clamp(3, 20)
}

#[allow(clippy::too_many_lines)]
fn saved_display(data: &Map<String, Value>, spec: &Spec) -> String {
    if spec.id=="composer-background" && crate::theme::composer_managed() { return "Appearance role · Inspect".into(); }
    if matches!(spec.id,"theme"|"color-depth"|"new-compact") {
        if let Some(value) = crate::theme::selection_setting(spec.id) { return value; }
    }
    current_display(data,spec)
}

pub(crate) fn skills_config() -> ox_resources::Config {
    ox_resources::Config { agent_dir: crate::plugins::agent_dir() }
}

pub(crate) fn skills_summary(selection: &ox_resources::skills::Selection) -> String {
    if selection.all_off && !selection.stacks.is_empty() {
        format!("{} stack only", selection.stacks.join(" + "))
    } else if selection.all_off {
        "all off".into()
    } else if selection.disabled.is_empty() {
        "all on".into()
    } else {
        format!("{} off", selection.disabled.len())
    }
}

fn current_display(data: &Map<String, Value>, spec: &Spec) -> String {
    if spec.id == "skills" { return skills_summary(&ox_resources::skills::Selection::load(&skills_config())); }
    if spec.id == "presentation-packs" { return "Browse and manage".into(); }
    if spec.id == "card-design" { return "02 Classic".into(); }
    if spec.id == "appearance-colors" { return "Inspect role overrides".into(); }
    if spec.id=="appearance-runtime-colors" {return "Inspect pairs".into();}
    if spec.id=="appearance-navigation" {return "Edit ranks".into();}
    if spec.id=="appearance-workzone-packs" {
        let snapshot = crate::workzone_packs::capture();
        return format!("{} {}", snapshot.effective().name, snapshot.effective().version);
    }
    if spec.id=="appearance-composer-packs" {
        let snapshot=crate::composer_packs::capture();
        return snapshot.effective().map_or_else(||"Classic".into(),|pack|format!("{} {}",pack.name,pack.version));
    }
    if spec.id == "appearance-inspect" { return "Open".into(); }
    if spec.id == "appearance-reload" { return "Reload".into(); }
    let raw = match spec.id {
        "display-language" => {
            match display_language_from(data) {
                Some("en") => LANGUAGE_ENGLISH,
                Some("ko") => LANGUAGE_KOREAN,
                _ => LANGUAGE_AUTO,
            }
            .into()
        }
        "workzone-separator" => data.get("workzoneSeparator").and_then(Value::as_str).unwrap_or("center").to_string(),
        "composer-background" => data.get("composerBackground").and_then(Value::as_str).unwrap_or("theme").to_string(),
        "sidebar-machines" => data.get("sidebarMachines").and_then(Value::as_str).unwrap_or(SIDEBAR_MACHINES_AUTO).to_string(),
        "sidebar-machines-view" => sidebar_machines_view_from(data),
        "code-theme" => data.get("codeTheme").and_then(Value::as_str).unwrap_or("theme").to_string(),
        "color-depth" => data.get("colorDepth").and_then(Value::as_str).unwrap_or("auto").to_string(),
        "output-view" => data.get("outputView").and_then(Value::as_str).unwrap_or("reading").to_string(),
        "output-format" => data.get("outputFormat").and_then(Value::as_str).unwrap_or("auto").to_string(),
        "autocompact" => bool_text(data.get("autoCompact"), true),
        "steering-mode" => data
            .get("steeringMode")
            .and_then(Value::as_str)
            .unwrap_or("all")
            .to_string(),
        "follow-up-mode" => data
            .get("followUpMode")
            .and_then(Value::as_str)
            .unwrap_or("one-at-a-time")
            .to_string(),
        "transport" => data
            .get("transport")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string(),
        "http-idle-timeout" => http_idle_label(
            data.get("httpIdleTimeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(300_000),
        ),
        "skill-commands" => bool_text(data.get("enableSkillCommands"), true),
        "hide-thinking" => bool_text(data.get("hideThinkingBlock"), false),
        "mermaid-rendering" => data
            .get("markdown")
            .and_then(|value| value.get("mermaid"))
            .and_then(Value::as_str)
            .unwrap_or("streaming")
            .to_string(),
        "math-rendering" => bool_text(data.get("markdown").and_then(|value| value.get("math")), true),
        "cache-miss-notices" => bool_text(data.get("showCacheMissNotices"), false),
        "collapse-changelog" => bool_text(data.get("collapseChangelog"), false),
        "quiet-startup" => bool_text(data.get("quietStartup"), false),
        "default-project-trust" => {
            trust_label(data.get("defaultProjectTrust").and_then(Value::as_str))
        }
        "double-escape-action" => data
            .get("doubleEscapeAction")
            .and_then(Value::as_str)
            .unwrap_or("tree")
            .to_string(),
        "tree-filter-mode" => data
            .get("treeFilterMode")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string(),
        "model-thinking" => model_thinking_summary(data),
        "show-hardware-cursor" => bool_text(data.get("showHardwareCursor"), true),
        "fullscreen-scrollbar" => data
            .get("fullscreenScrollbar")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string(),
        "tui-mode" => match data.get("tuiMode").and_then(Value::as_str) {
            Some("scroll") => "scroll".to_string(),
            Some("inline") => "inline".to_string(),
            _ => "sticky".to_string(),
        },
        "zones-reach" => match data.get("zonesReach").and_then(Value::as_str) {
            Some("band") => "band".to_string(),
            _ => "visible".to_string(),
        },
        "resize-witness" => match data.get("resizeWitness").and_then(Value::as_str) {
            Some("off") => "off".to_string(),
            _ => "auto".to_string(),
        },
        "runtime-row" => match data.get("runtimeRow").and_then(Value::as_bool) {
            Some(false) => "off".to_string(),
            _ => "on".to_string(),
        },
        "status-line" => match data.get("statusLine").and_then(Value::as_str) {
            Some("compact") => "compact".into(),
            Some("off") => "off".into(),
            _ => "auto".into(),
        },
        "jev-status" => if data.get("jevStatus").and_then(Value::as_bool).unwrap_or(false) { "on" } else { "off" }.into(),
        "status-icons" => glyph_preference_in(data).unwrap_or(crate::glyphs::mode()).name().into(),
        "status-animation" => if data.get("statusAnimation").and_then(Value::as_bool).unwrap_or(true) { "on" } else { "off" }.into(),
        "fullscreen-copy-on-select" => bool_text(data.get("fullscreenCopyOnSelect"), true),
        "fullscreen-exit-output" => data
            .get("fullscreenExitOutput")
            .and_then(Value::as_str)
            .unwrap_or("transcript")
            .to_string(),
        "editor-padding" => data
            .get("editorPaddingX")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .to_string(),
        "output-padding" => {
            if data.get("outputPad").and_then(Value::as_u64) == Some(1) {
                "1".into()
            } else {
                "0".into()
            }
        }
        "scroll-inset" => data
            .get("scrollInset")
            .and_then(Value::as_u64)
            .map_or_else(|| "auto".to_string(), |n| n.min(3).to_string()),
        "quit" => QUIT_DETACH.to_string(),
        "scroll-mouse" => data
            .get("scrollMouse")
            .and_then(Value::as_str)
            .unwrap_or(SCROLL_MOUSE_HOST)
            .to_string(),
        "roots-side" => data
            .get("rootsSide")
            .and_then(Value::as_str)
            .unwrap_or(ROOTS_SIDE_LEFT)
            .to_string(),
        "roots-panel" => data
            .get("rootsPanel")
            .and_then(Value::as_str)
            .unwrap_or(ROOTS_PANEL_AUTO)
            .to_string(),
        "roots-folded" => data
            .get("rootsFolded")
            .and_then(Value::as_str)
            .unwrap_or(ROOTS_FOLDED_OPEN)
            .to_string(),
        "native-detach" => data
            .get("nativeDetach")
            .and_then(Value::as_str)
            .unwrap_or(NATIVE_DETACH_BACKSLASH)
            .to_string(),
        "auto-chat" => match data.get("autoChat").and_then(Value::as_bool) {
            Some(false) => AUTO_CHAT_OFF.to_string(),
            _ => AUTO_CHAT_ON.to_string(),
        },
        "notify" => data
            .get("notify")
            .and_then(Value::as_str)
            .unwrap_or(NOTIFY_TOAST)
            .to_string(),
        "notify-sound" => data
            .get("notifySound")
            .and_then(Value::as_str)
            .unwrap_or(NOTIFY_SOUND_OFF)
            .to_string(),
        "sidebar-width" => return sidebar_width_from(data).to_string(),
        "right-sidebar-width" => return right_sidebar_width_from(data).to_string(),
        "right-sidebar-mode" => right_sidebar_mode_from(data),
        "sidebar-badge-style" => sidebar_badge_style_from(data).to_string(),
        "sidebar-single-runtime" => sidebar_single_runtime_from(data).to_string(),
        "sidebar-empty-memo" => sidebar_empty_memo_from(data).to_string(),
        "sidebar-scrollbar" => sidebar_scrollbar_from(data).to_string(),
        "sidebar-folder-colors" => sidebar_folder_colors_from(data).to_string(),
        "sidebar-left-gap" => {
            if sidebar_left_gap_from(data) { SIDEBAR_LEFT_GAP_ON } else { SIDEBAR_LEFT_GAP_OFF }.to_string()
        }
        "classic-layout" => {
            if classic_layout_from(data) { CLASSIC_LAYOUT_ON } else { CLASSIC_LAYOUT_OFF }.to_string()
        }
        "theme" => return theme_from(data),
        "shell-mode" => terminal_text(data, "shellMode").unwrap_or("auto").to_string(),
        "new-terminal-cwd" => return terminal_text(data, "newCwd").unwrap_or("follow").to_string(),
        "tool-output-limit" => data
            .get("toolOutputLimit")
            .and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string())))
            .unwrap_or_else(|| "5".to_string()),
        "autocomplete-max-visible" => data
            .get("autocompleteMaxVisible")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .to_string(),
        "clear-on-shrink" => bool_text(terminal(data).get("clearOnShrink"), false),
        "terminal-progress" => bool_text(terminal(data).get("showTerminalProgress"), false),
        "stream-fps" => data
            .get("streamFps")
            .and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string())))
            .unwrap_or_else(|| "30".to_string()),
        "spinner-interval-ms" => data
            .get("spinnerIntervalMs")
            .and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string())))
            .unwrap_or_else(|| "80".to_string()),
        "unattached-timeout" => data
            .get("unattachedTimeoutMinutes")
            .and_then(Value::as_u64)
            .map_or_else(|| "30".to_string(), |minutes| if minutes == 0 { "off".to_string() } else { minutes.to_string() }),
        _ => spec.values[0].to_string(),
    };
    if spec.id == "model-thinking" || spec.values.iter().any(|value| *value == raw) {
        raw
    } else {
        spec.values[0].to_string()
    }
}

#[allow(clippy::too_many_lines)]
fn write_display(data: &mut Map<String, Value>, spec: &Spec, display: &str) -> Result<(), String> {
    match spec.id {
        "display-language" => {
            let language = match display {
                LANGUAGE_ENGLISH => "en",
                LANGUAGE_KOREAN => "ko",
                _ => "auto",
            };
            data.insert("displayLanguage".into(), json!(language));
        }
        "workzone-separator" => { data.insert("workzoneSeparator".into(), json!(display)); }
        "composer-background" => { data.insert("composerBackground".into(), json!(display)); }
        "sidebar-machines" => { data.insert("sidebarMachines".into(), json!(display)); }
        "sidebar-machines-view" => write_sidebar_machines_view(data, display),
        "color-depth" => { data.insert("colorDepth".into(), json!(display)); }
        "output-view" => { data.insert("outputView".into(), json!(display)); }
        "output-format" => { data.insert("outputFormat".into(), json!(display)); }
        "code-theme" => { data.insert("codeTheme".into(), json!(display)); }
        "autocompact" => {
            data.insert("autoCompact".into(), json!(display == "true"));
        }
        "steering-mode" => {
            data.insert("steeringMode".into(), json!(display));
        }
        "follow-up-mode" => {
            data.insert("followUpMode".into(), json!(display));
        }
        "transport" => {
            data.insert("transport".into(), json!(display));
        }
        "http-idle-timeout" => {
            data.insert("httpIdleTimeoutMs".into(), json!(http_idle_ms(display)));
        }
        "skill-commands" => {
            data.insert("enableSkillCommands".into(), json!(display == "true"));
        }
        "hide-thinking" => {
            data.insert("hideThinkingBlock".into(), json!(display == "true"));
        }
        "mermaid-rendering" => {
            let mut markdown = data
                .get("markdown")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            markdown.insert("mermaid".into(), json!(display));
            data.insert("markdown".into(), Value::Object(markdown));
        }
        "math-rendering" => {
            let mut markdown = data
                .get("markdown")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            markdown.insert("math".into(), json!(display == "true"));
            data.insert("markdown".into(), Value::Object(markdown));
        }
        "cache-miss-notices" => {
            data.insert("showCacheMissNotices".into(), json!(display == "true"));
        }
        "collapse-changelog" => {
            data.insert("collapseChangelog".into(), json!(display == "true"));
        }
        "quiet-startup" => {
            data.insert("quietStartup".into(), json!(display == "true"));
        }
        "default-project-trust" => {
            data.insert("defaultProjectTrust".into(), json!(trust_store(display)));
        }
        "double-escape-action" => {
            data.insert("doubleEscapeAction".into(), json!(display));
        }
        "tree-filter-mode" => {
            data.insert("treeFilterMode".into(), json!(display));
        }
        "model-thinking" => {}
        "show-hardware-cursor" => {
            data.insert("showHardwareCursor".into(), json!(display == "true"));
        }
        "fullscreen-scrollbar" => {
            data.insert("fullscreenScrollbar".into(), json!(display));
        }
        "tui-mode" => {
            data.insert("tuiMode".into(), json!(display));
        }
        "zones-reach" => {
            data.insert("zonesReach".into(), json!(display));
        }
        "resize-witness" => {
            data.insert("resizeWitness".into(), json!(display));
        }
        "runtime-row" => {
            data.insert("runtimeRow".into(), json!(display == "on"));
        }
        "status-line" => { data.insert("statusLine".into(), json!(display)); }
        "jev-status" => { data.insert("jevStatus".into(), json!(display == "on")); }
        "status-icons" => { data.insert("glyphs".into(), json!(display));data.remove("statusIcons"); }
        "status-animation" => { data.insert("statusAnimation".into(), json!(display == "on")); }
        "fullscreen-copy-on-select" => {
            data.insert("fullscreenCopyOnSelect".into(), json!(display == "true"));
        }
        "fullscreen-exit-output" => {
            data.insert("fullscreenExitOutput".into(), json!(display));
        }
        "editor-padding" => {
            let n: u64 = display.parse().unwrap_or(0);
            data.insert("editorPaddingX".into(), json!(n));
        }
        "output-padding" => {
            let n: u64 = display.parse().unwrap_or(1);
            data.insert("outputPad".into(), json!(n));
        }
        "quit" => {
            data.insert("quit".into(), json!(display));
        }
        "scroll-mouse" => {
            data.insert("scrollMouse".into(), json!(display));
        }
        "roots-side" => {
            data.insert("rootsSide".into(), json!(display));
        }
        "roots-panel" => {
            data.insert("rootsPanel".into(), json!(display));
        }
        "roots-folded" => {
            data.insert("rootsFolded".into(), json!(display));
        }
        "native-detach" => {
            data.insert("nativeDetach".into(), json!(display));
        }
        "auto-chat" => {
            data.insert("autoChat".into(), json!(display == AUTO_CHAT_ON));
        }
        "notify" => {
            data.insert("notify".into(), json!(display));
        }
        "notify-sound" => {
            data.insert("notifySound".into(), json!(display));
        }
        "sidebar-width" => {
            let width: usize = display.parse().unwrap_or(SIDEBAR_WIDTH_DEFAULT);
            data.insert("sidebarWidth".into(), json!(width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)));
        }
        "right-sidebar-width" => {
            let width: usize = display.parse().unwrap_or(RIGHT_SIDEBAR_WIDTH_DEFAULT);
            data.insert("rightSidebarWidth".into(), json!(width.clamp(RIGHT_SIDEBAR_WIDTH_MIN, RIGHT_SIDEBAR_WIDTH_MAX)));
        }
        "right-sidebar-mode" => {
            data.insert("rightSidebarMode".into(), json!(display));
        }
        "sidebar-badge-style" => {
            data.insert("sidebarBadgeStyle".into(), json!(display));
        }
        "sidebar-single-runtime" => {
            data.insert("sidebarSingleRuntime".into(), json!(display));
        }
        "sidebar-empty-memo" => {
            data.insert("sidebarEmptyMemo".into(), json!(display));
        }
        "sidebar-scrollbar" => {
            data.insert("sidebarScrollbar".into(), json!(display));
        }
        "sidebar-folder-colors" => {
            data.insert("sidebarFolderColors".into(), json!(display));
        }
        "sidebar-left-gap" => {
            data.insert("sidebarLeftGap".into(), json!(display == SIDEBAR_LEFT_GAP_ON));
        }
        "classic-layout" => {
            data.insert("classicLayout".into(), json!(display == CLASSIC_LAYOUT_ON));
        }
        "theme" => {
            data.insert("theme".into(), json!(display));
        }
        "shell-mode" => set_terminal_text(data, "shellMode", display),
        "new-terminal-cwd" => set_terminal_text(data, "newCwd", display),
        "scroll-inset" => match display.parse::<u64>() {
            Ok(n) => {
                data.insert("scrollInset".into(), json!(n.min(3)));
            }
            Err(_) => {
                data.remove("scrollInset");
            }
        },
        "tool-output-limit" => {
            data.insert("toolOutputLimit".into(), json!(display));
        }
        "autocomplete-max-visible" => {
            let n: u64 = display.parse().unwrap_or(5);
            data.insert("autocompleteMaxVisible".into(), json!(n));
        }
        "clear-on-shrink" => set_terminal(data, "clearOnShrink", display == "true"),
        "terminal-progress" => set_terminal(data, "showTerminalProgress", display == "true"),
        "stream-fps" => {
            data.insert("streamFps".into(), json!(display));
        }
        "spinner-interval-ms" => {
            let n: u64 = display.parse().unwrap_or(80);
            data.insert("spinnerIntervalMs".into(), json!(n));
        }
        "unattached-timeout" => {
            data.insert("unattachedTimeoutMinutes".into(), json!(display.parse::<u64>().unwrap_or(0)));
        }
        other => return Err(format!("unknown setting {other}")),
    }
    Ok(())
}

fn terminal(data: &Map<String, Value>) -> Map<String, Value> {
    data.get("terminal")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn set_terminal(data: &mut Map<String, Value>, key: &str, value: bool) {
    let mut terminal = terminal(data);
    terminal.insert(key.into(), json!(value));
    data.insert("terminal".into(), Value::Object(terminal));
}

fn bool_text(value: Option<&Value>, default: bool) -> String {
    if value.and_then(Value::as_bool).unwrap_or(default) {
        "true".into()
    } else {
        "false".into()
    }
}

fn trust_label(value: Option<&str>) -> String {
    match value {
        Some("always") => "Always trust".into(),
        Some("never") => "Never trust".into(),
        _ => "Ask".into(),
    }
}

pub fn model_thinking_levels() -> Map<String, Value> {
    let engine_path = env::var("OX_CODING_AGENT_DIR").ok().filter(|dir| !dir.is_empty())
        .map(PathBuf::from).unwrap_or_else(|| ox_protocol::paths::ox_root(&crate::home::directory().unwrap_or_else(|| ".".into())))
        .join("engine-settings.json");
    let engine = read_path(&engine_path);
    let data = if engine.contains_key("modelThinkingLevels") { engine } else { Arc::unwrap_or_clone(read()) };
    data
        .get("modelThinkingLevels")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn model_thinking_summary(_data: &Map<String, Value>) -> String {
    let count = model_thinking_levels().len();
    if count == 0 {
        "none".into()
    } else {
        format!("{count} configured")
    }
}

pub fn fullscreen_scrollbar() -> String {
    match read().get("fullscreenScrollbar").and_then(Value::as_str) {
        Some("always") => "always",
        Some("hidden") => "hidden",
        _ => "auto",
    }.into()
}

fn http_idle_label(ms: u64) -> String {
    match ms {
        30_000 => "30 sec".into(),
        60_000 => "1 min".into(),
        120_000 => "2 min".into(),
        0 => "disabled".into(),
        _ => "5 min".into(),
    }
}

fn http_idle_ms(display: &str) -> u64 {
    match display {
        "30 sec" => 30_000,
        "1 min" => 60_000,
        "2 min" => 120_000,
        "disabled" => 0,
        _ => 300_000,
    }
}

fn trust_store(display: &str) -> &'static str {
    match display {
        "Always trust" => "always",
        "Never trust" => "never",
        _ => "ask",
    }
}

pub(crate) fn settings_path() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("settings.json");
        }
    }
    ox_protocol::paths::ox_root(&crate::home::directory().unwrap_or_else(|| ".".into())).join("settings.json")
}

fn read() -> Arc<Map<String, Value>> {
    let Some(frame) = FRAME.with(std::cell::Cell::get) else {
        return read_now(settings_path());
    };
    let kept = FRAME_READ.with(|kept| {
        kept.borrow().as_ref().filter(|(at, _)| *at == frame).map(|(_, data)| Arc::clone(data))
    });
    if let Some(data) = kept {
        return data;
    }
    let data = read_now(settings_path());
    FRAME_READ.with(|kept| *kept.borrow_mut() = Some((frame, Arc::clone(&data))));
    data
}

fn read_now(path: PathBuf) -> Arc<Map<String, Value>> {
    let asked = std::time::Instant::now();
    let stamp = file_stamp(&path);
    with_kept_settings(|kept| {
        if let (Some(stamp), Some(held)) = (&stamp, kept.as_ref()) {
            if held.path == path && held.stamp == *stamp && held.read.elapsed() < SETTINGS_KEEP_FOR {
                return Arc::clone(&held.data);
            }
        }
        let data = Arc::new(read_path(&path));
        *kept = stamp.filter(FileStamp::settled).map(|stamp| KeptSettings { path, stamp, read: asked, data: Arc::clone(&data) });
        data
    })
}

thread_local! {
    static FRAME: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    static FRAME_READ: std::cell::RefCell<Option<(u64, Arc<Map<String, Value>>)>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn within_frame<R>(draw: impl FnOnce() -> R) -> R {
    static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    struct Outer(Option<u64>);
    impl Drop for Outer {
        fn drop(&mut self) {
            FRAME.with(|frame| frame.set(self.0));
        }
    }
    let frame = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _outer = Outer(FRAME.with(|current| current.replace(Some(frame))));
    draw()
}

fn with_kept_settings<R>(f: impl FnOnce(&mut Option<KeptSettings>) -> R) -> R {
    {
        static KEPT: std::sync::Mutex<Option<KeptSettings>> = std::sync::Mutex::new(None);
        f(&mut KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

const SETTINGS_KEEP_FOR: std::time::Duration = std::time::Duration::from_secs(1);

const SETTINGS_SETTLED: std::time::Duration = std::time::Duration::from_secs(2);

struct KeptSettings {
    path: PathBuf,
    stamp: FileStamp,
    read: std::time::Instant,
    data: Arc<Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    identity: u64,
    len: u64,
    modified: Option<std::time::SystemTime>,
    changed: Option<std::time::SystemTime>,
}

impl FileStamp {
    fn settled(&self) -> bool {
        self.changed.or(self.modified).is_some_and(|at| {
            std::time::SystemTime::now().duration_since(at).is_ok_and(|age| age >= SETTINGS_SETTLED)
        })
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let changed = u64::try_from(metadata.ctime()).ok().zip(u32::try_from(metadata.ctime_nsec()).ok())
            .map(|(seconds, nanos)| std::time::UNIX_EPOCH + std::time::Duration::new(seconds, nanos));
        Some(FileStamp { identity: metadata.ino(), len: metadata.len(), modified: metadata.modified().ok(), changed })
    }
    #[cfg(not(unix))]
    {
        Some(FileStamp { identity: 0, len: metadata.len(), modified: metadata.modified().ok(), changed: None })
    }
}

fn read_path(path: &Path) -> Map<String, Value> {
    let Ok(body) = fs::read_to_string(path) else {
        return Map::new();
    };
    serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn update<T>(edit: impl FnOnce(&mut Map<String, Value>) -> Result<T, String>) -> Result<T, String> {
    let store = settings_store()?;
    let captured = store.read().map_err(|error| error.to_string())?;
    let mut document = captured.document.clone().unwrap_or_else(|| Value::Object(Map::new()));
    let data = document.as_object_mut().ok_or("settings root must be an object")?;
    let result = edit(data)?;
    store.commit(&captured, &document).map_err(|error| error.to_string())?;
    Ok(result)
}

pub(crate) fn settings_store() -> Result<lib_presentation_store::JsonStore, String> {
    document_store(settings_path())
}

pub(crate) fn presentation_store() -> Result<lib_presentation_store::JsonStore, String> {
    document_store(settings_path().with_file_name("presentation.json"))
}

#[derive(Clone, Debug)]
pub(crate) struct AppearanceFiles {
    pub logical: PathBuf,
    pub settings: lib_presentation_store::JsonStore,
    pub presentation: lib_presentation_store::JsonStore,
    pub themes: PathBuf,
}

pub(crate) fn appearance_files_at(logical: PathBuf) -> Result<AppearanceFiles, String> {
    Ok(AppearanceFiles {
        logical: logical.clone(),
        settings: document_store(logical.clone())?,
        presentation: document_store(logical.with_file_name("presentation.json"))?,
        themes: logical.with_file_name("themes"),
    })
}

fn document_store(path: PathBuf) -> Result<lib_presentation_store::JsonStore, String> {
    let path = match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() =>
            fs::canonicalize(&path).map_err(|error| format!("{}: {error}", path.display()))?,
        Ok(_) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => path,
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    Ok(lib_presentation_store::JsonStore::new(path))
}

