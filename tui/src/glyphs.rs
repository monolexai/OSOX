use std::cell::Cell;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum Mode {#[default] Unicode,Nerd,Ascii}
impl Mode {
    pub(crate) fn parse(value:&str)->Option<Self> {match value {"unicode"=>Some(Self::Unicode),"nerd"=>Some(Self::Nerd),"ascii"=>Some(Self::Ascii),_=>None}}
    pub(crate) fn name(self)->&'static str {match self {Self::Unicode=>"unicode",Self::Nerd=>"nerd",Self::Ascii=>"ascii"}}
}
thread_local! {
    static MODE:Cell<Mode>=const{Cell::new(Mode::Unicode)};
    static HOST_NERD:Cell<bool>=const{Cell::new(false)};
}
pub(crate) fn mode()->Mode {MODE.get()}
pub(crate) fn ascii()->bool {mode()==Mode::Ascii}
fn resolve(choice:Option<Mode>,host_nerd:bool)->Mode {choice.unwrap_or(if host_nerd {Mode::Nerd}else{Mode::Unicode})}
pub(crate) fn configure(host_nerd:bool)->bool {
    HOST_NERD.set(host_nerd);let next=resolve(crate::settings::glyph_preference(),host_nerd);
    MODE.replace(next)!=next
}
pub(crate) fn refresh()->bool {configure(HOST_NERD.get())}
pub(crate) struct Scope {mode:Mode,host:bool}
impl Drop for Scope {fn drop(&mut self){MODE.set(self.mode);HOST_NERD.set(self.host);}}
pub(crate) fn bind(host_nerd:bool)->Scope {
    let prior=Scope{mode:mode(),host:HOST_NERD.get()};configure(host_nerd);prior
}
pub(crate) fn pick(unicode:&'static str,nerd:&'static str,ascii:&'static str)->&'static str {
    match mode(){Mode::Unicode=>unicode,Mode::Nerd=>nerd,Mode::Ascii=>ascii}
}
pub(crate) fn separator()->&'static str {pick(" · "," · "," | ")}
pub(crate) fn ascii_spinner(step:usize)->&'static str {["|","/","-","\\"][step%4]}

pub(crate) fn decoration(text:&'static str)->String {
    if !ascii(){return text.into();}
    text.chars().map(|ch|match ch {'─'|'━'=>'-','│'|'┃'=>'|','└'|'┌'|'┐'|'┘'|'╭'|'╮'|'╰'|'╯'|'┤'|'├'=>'+',
        '•'|'●'|'·'=>'*','✓'|'✔'=>'+','⚠'|'■'=>'!','□'=>'[','↳'=>'>',other=>other}).collect()
}

