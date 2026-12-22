#[derive(Clone, Debug)]
pub enum Multiplexer {
    Tmux { version: Option<String> },
    Zellij { version: Option<String> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalName {
    Ghostty,
    Iterm2,
    WezTerm,
    Kitty,
    VsCode,
    Alacritty,
    WindowsTerminal,
    Konsole,
    GnomeTerminal,
    Vte,
    AppleTerminal,
    WarpTerminal,
    Dumb,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct TerminalInfo {
    pub name: TerminalName,
    pub term_program: Option<String>,
    pub version: Option<String>,
    pub term: Option<String>,
    pub multiplexer: Option<Multiplexer>,
}

pub fn terminal_info() -> TerminalInfo {
    TerminalInfo {
        name: TerminalName::Unknown,
        term_program: None,
        version: None,
        term: None,
        multiplexer: None,
    }
}
