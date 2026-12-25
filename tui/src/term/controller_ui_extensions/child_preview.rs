use crate::display::{DisplayLimits, DisplaySession};
use crate::selector::Overlay;
use crate::terminal_source::{ChatSurface, ChatUpdate};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

enum Source {
    Journal(Receiver<Result<String, String>>),
    Chat {
        reader: Box<dyn ChatSurface>,
        display: Option<DisplaySession>,
        pending: Option<String>,
    },
}

pub(in super::super) struct Preview {
    pub(in super::super) overlay: Overlay,
    pub(super) selector: String,
    source: Option<Source>,
}

impl Preview {
    pub(super) fn journal(title: &str, selector: String, path: PathBuf) -> Self {
        let mut preview = Self::new(title, selector);
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new().name("ox-child-preview".into()).spawn(move || {
            let _ = send.send(crate::rpc::canonical::Display::recorded_text(&path));
        }) {
            Ok(_) => preview.source = Some(Source::Journal(receive)),
            Err(error) => preview.show(Err(error.to_string())),
        }
        preview
    }

    pub(super) fn chat(title: &str, selector: String, reader: Result<Box<dyn ChatSurface>, String>) -> Self {
        let mut preview = Self::new(title, selector);
        match reader.and_then(|mut reader| {
            reader.window(super::super::bound_controller::CHAT_WINDOW_OPEN_BLOCKS, 0)?;
            Ok(reader)
        }) {
            Ok(reader) => preview.source = Some(Source::Chat { reader, display: None, pending: None }),
            Err(error) => preview.show(Err(error)),
        }
        preview
    }

    fn new(title: &str, selector: String) -> Self {
        let title = crate::paint::safe_row(title);
        Self { overlay: Overlay::child_reader(&title), selector, source: None }
    }

    fn show(&mut self, answer: Result<String, String>) {
        self.overlay.child_reader_text(match answer {
            Ok(text) if text.trim().is_empty() => "No recorded messages".into(),
            Ok(text) => text,
            Err(error) => format!("Conversation unavailable: {}", crate::paint::safe_row(&error)),
        });
    }

    pub(in super::super) fn waiting(&self) -> bool {
        match &self.source {
            Some(Source::Journal(_)) => true,
            Some(Source::Chat { display, pending, .. }) => display.is_none() || pending.is_some(),
            None => false,
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let answer = match self.source.as_mut() {
            Some(Source::Journal(receiver)) => {
                let answer = match receiver.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Empty) => return false,
                    Err(TryRecvError::Disconnected) => Err("Child history reader closed".into()),
                };
                self.source = None;
                answer
            }
            Some(Source::Chat { reader, display, pending }) => {
                let mut changed = false;
                while let Some(update) = reader.poll() {
                    match update {
                        ChatUpdate::Window(value) | ChatUpdate::SdkCanonicalWindow { window: value, .. } => {
                            let accepted = crate::display::accept_source_display(Some(&self.selector), &value)
                                .and_then(|window| {
                                    let key = window.window().session.clone();
                                    display.get_or_insert_with(|| DisplaySession::new(key, DisplayLimits::default()))
                                        .commit(window).map_err(|error| error.to_string())
                                });
                            if let Some(token) = value["ownerToken"].as_str() {
                                reader.window_settled(token, accepted.is_ok());
                            }
                            match accepted {
                                Ok(()) => changed = true,
                                Err(error) if display.is_none() => {
                                    self.source = None;
                                    self.show(Err(error));
                                    return true;
                                }
                                Err(_) => {}
                            }
                        }
                        ChatUpdate::Payload(value) => {
                            let digest = pending.take();
                            if let Some(target) = display.as_mut() {
                                if let Err(error) = serde_json::from_value(value).map_err(|error| error.to_string())
                                    .and_then(|chunk| target.accept_payload_chunk(chunk).map_err(|error| error.to_string())) {
                                    if let Some(digest) = digest {
                                        target.refuse_payload(&digest, error);
                                    }
                                }
                                changed = true;
                            }
                        }
                        ChatUpdate::Failed(error) if display.is_none() => {
                            self.source = None;
                            self.show(Err(error));
                            return true;
                        }
                        ChatUpdate::Failed(error) => {
                            if let (Some(target), Some(digest)) = (display.as_mut(), pending.take()) {
                                target.refuse_payload(&digest, error);
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                }
                if !changed { return false; }
                let Some(target) = display.as_mut() else { return false };
                let Some(mut translation) = target.conversation(false, "") else { return false };
                if pending.is_none() {
                    while let Some(request) = translation.wanted.first() {
                        match reader.payload(request.owner_token.clone(), request.digest.clone(),
                            request.offset, u64::from(request.limit)) {
                            Ok(()) => {
                                *pending = Some(request.digest.clone());
                                break;
                            }
                            Err(error) => target.refuse_payload(&request.digest, error),
                        }
                        translation = target.conversation(false, "").unwrap_or_default();
                    }
                }
                let mut transcript = crate::paint::Transcript::default();
                for step in translation.steps { step.apply(&mut transcript); }
                Ok(crate::paint::ansi_strip(&transcript.lines().join("\n")).into_owned())
            }
            None => return false,
        };
        self.show(answer);
        true
    }
}
