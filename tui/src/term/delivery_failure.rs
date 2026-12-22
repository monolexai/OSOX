use super::*;

const SCOPE:&str="delivery-result";
const CHECK:&str="\u{1e}delivery-check:";
const DISMISS:&str="\u{1e}delivery-dismiss:";

#[derive(Clone)]
pub(super) struct Failure {
    pub source:SessionKey,
    pub selector:Option<String>,
    pub first_prompt:bool,
    pub submission:u64,
    pub context:&'static str,
    pub uncertain:bool,
    pub restored_revision:Option<u64>,
    pub reason:String,
}

impl Failure {
    pub fn new(source:SessionKey,selector:Option<String>,submission:u64,context:&'static str,
        uncertain:bool,reason:&str)->Self {
        Self {source,selector,first_prompt:false,submission,context,uncertain,restored_revision:None,reason:public_reason(reason)}
    }
    pub fn matches(&self,source:&SessionKey,selector:Option<&str>)->bool {
        &self.source==source&&self.selector.as_deref()==selector
    }
    fn visible_for(&self, source: &SessionKey, selector: Option<&str>) -> bool {
        self.matches(source, selector) || (self.first_prompt && self.selector.is_none() && &self.source == source)
    }
    pub fn headline(&self)->&'static str {
        if self.uncertain {"Delivery unconfirmed"}else{"Message needs attention"}
    }
    pub fn notice(&self)->String {
        format!("{} · /command-result · {}",self.headline(),self.reason)
    }
}

fn public_reason(reason:&str)->String {
    let bounded=reason.chars().take(4096).collect::<String>();
    let lower=bounded.to_ascii_lowercase();
    let compact=lower.chars().filter(|c|!c.is_whitespace()).collect::<String>();
    let private=["authorization:","bearer ","cookie:","password=","password:","secret=",
        "access_token=","client_secret=","api_key=","api-key:","?token=","&token=",
        "stack backtrace","stack trace","panicked at","thread '","traceback (", ".rs:"];
    let private_json=["\"api_key\":","\"access_token\":","\"client_secret\":","\"password\":",
        "\"secret\":","\"grant_id\":","\"token\":"];
    if private.iter().any(|marker|lower.contains(marker))||private_json.iter().any(|marker|compact.contains(marker)) {
        return "Private source diagnostics were withheld. Inspect the original source status before another message.".into();
    }
    let text=bounded.chars().map(|c|if c.is_control()||crate::terminal_source::hidden(c){' '}else{c})
        .take(512).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty(){"The source returned no public delivery detail.".into()}else{text}
}

impl UiLoop {
    pub(super) fn delivery_failure(&self)->Option<&Failure> {
        let bound=self.bound.as_ref()?;
        self.drafts.failure.as_ref().filter(|failure|failure.visible_for(&self.draft_key(),
            bound.link.as_ref().and_then(|link|link.selector.as_deref())))
    }
    pub(super) fn delivery_failure_notice(&self)->Option<String> {
        self.native.is_none().then(||self.delivery_failure().map(Failure::notice)).flatten()
    }
    pub(super) fn remember_delivery_failure(&mut self,failure:Failure) {
        let current=self.draft_key();self.drafts.remember_failure(&current,failure);
    }
    pub(super) fn with_delivery_result(&self,mut items:Vec<slash::SlashItem>)->Vec<slash::SlashItem> {
        if self.delivery_failure().is_some() {
            if let Some(item)=items.iter_mut().find(|item|item.value=="command-result") {
                item.description="Review this message's delivery issue".into();
            }else{items.push(slash::SlashItem {value:"command-result".into(),label:"/command-result".into(),
                description:"Review this message's delivery issue".into()});}
        }
        items
    }
    pub(super) fn delivery_failure_command(&mut self,line:&str,editor:bool)->bool {
        if line.trim()!="/command-result"{return false;}
        let Some(failure)=self.delivery_failure().cloned()else{return false;};
        if editor{self.input.clear();}
        let mut items=vec![
            Item{label:failure.headline().into(),description:format!("{} · message #{}",failure.context,failure.submission),..Default::default()},
            Item{label:"Source report".into(),description:failure.reason.clone(),copy:failure.reason.clone(),..Default::default()},
        ];
        if failure.uncertain {
            items.push(Item{label:"Check original result".into(),
                description:"Read the retained send result and keep the draft while it is unconfirmed".into(),
                value:format!("{CHECK}{}",failure.submission),..Default::default()});
        }
        items.push(Item{label:"Dismiss notice".into(),description:"Keeps the draft and next-message choices".into(),
            value:format!("{DISMISS}{}",failure.submission),..Default::default()});
        self.overlay=Some(Overlay::value_menu("Message delivery",items).scoped_to(SCOPE));
        self.palette=None;self.sides.focus(None);self.dirty=true;true
    }
    pub(super) fn check_prompt_result(&mut self,id:u64) {
        let result=self.bound.as_mut().ok_or_else(||"The original Chat is unavailable".to_owned())
            .and_then(|bound|bound.chat.query_prompt_result(id));
        let status=match result {
            Ok(())=>"Checking the original delivery result · draft kept".into(),
            Err(reason)=>format!("Original result unavailable · {reason} · draft kept"),
        };
        self.transcript.show_status(&status);
        self.dirty=true;
    }
    pub(super) fn delivery_failure_action(&mut self,token:&str)->bool {
        if let Some(id)=token.strip_prefix(CHECK) {
            if let Some(failure)=self.delivery_failure().filter(|failure|id.parse::<u64>().ok()==Some(failure.submission)) {
                let id=failure.submission;
                if self.overlay.as_ref().is_some_and(|overlay|overlay.in_scope(SCOPE)){self.overlay=None;}
                self.check_prompt_result(id);
            }
            return true;
        }
        let Some(id)=token.strip_prefix(DISMISS)else{return false;};
        if let Some(failure)=self.delivery_failure().cloned().filter(|failure|id.parse::<u64>().ok()==Some(failure.submission)) {
            self.drafts.dismiss_failure(&failure.source,failure.selector.as_deref(),failure.submission);
            if let Some(bound)=self.bound.as_mut(){bound.echoes.drop_undelivered(failure.submission);}
            if self.overlay.as_ref().is_some_and(|overlay|overlay.in_scope(SCOPE)){self.overlay=None;}
            self.transcript.show_status("Delivery notice dismissed");
        }else{self.transcript.show_status("The delivery notice changed; open its current details");}
        self.dirty=true;true
    }
}

#[cfg(test)]
#[test]
fn unconfirmed_first_message_follows_only_its_original_draft_source() {
    let source = SessionKey::BoundSource("original".into());
    let mut failure = Failure::new(source.clone(), None, 1, "Message send", true, "Waiting");
    let selector = Some("codex/codex-cli:allocated-thread");
    assert!(!failure.visible_for(&source, selector));
    failure.first_prompt = true;
    assert!(failure.visible_for(&source, selector));
    assert!(!failure.visible_for(&SessionKey::BoundSource("other".into()), selector));
}

