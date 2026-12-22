use super::{resolved::{Built,Captured},files,Colour};
use crate::terminal_source::{OfferPresentation,RuntimeDisplay};
use lib_presentation::{resolve::{LayerKind,RuntimeDefault,Snapshot},Color};
use std::sync::{Arc,RwLock};
use std::{collections::VecDeque,sync::{Mutex,OnceLock}};

static RUNTIMES: RwLock<Vec<RuntimeDisplay>> = RwLock::new(Vec::new());

const QUIET_CHIPS: [u8; 9] = [131, 95, 96, 60, 243, 59, 239, 23, 24];
pub(crate) const OXNET_ID: &str = "oxnet";
pub(crate) const OXNET_CHIP: u8 = 37;

fn default_chip(runtime: &RuntimeDisplay) -> u8 {
    if runtime.first_party { runtime.chip } else { quiet_chip(runtime.chip) }
}

fn default_chip_of(id: &str, served: u8) -> u8 {
    if id == OXNET_ID {
        return served;
    }
    let first_party = RUNTIMES.read().is_ok_and(|runtimes|
        runtimes.iter().any(|runtime| runtime.id == id && runtime.first_party));
    if first_party { served } else { quiet_chip(served) }
}

fn quiet_chip(served: u8) -> u8 {
    let (r, g, b) = ox_output::ansi256_rgb(served);
    QUIET_CHIPS.into_iter().min_by_key(|cell| {
        let (cr, cg, cb) = ox_output::ansi256_rgb(*cell);
        let square = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        square(r, cr) + square(g, cg) + square(b, cb)
    }).unwrap_or(243)
}

pub(super) fn resolve(captured: &Captured, placements: &[OfferPresentation]) -> Result<Snapshot,String> {
    let served=RUNTIMES.read().map_err(|_|"runtime presentation facts are unavailable")?.clone();
    let runtimes=crate::sidebar::runtimes::Runtimes::new(served);
    let mut base=captured.base.clone();
    base.runtimes=runtimes.listed().into_iter().map(|runtime| (runtime.id.clone(),RuntimeDefault {
        foreground:Color::Ansi(231),background:Color::Ansi(default_chip(runtime)),
    })).collect();
    if base.runtimes.contains_key("ox") {
        base.runtimes.entry(OXNET_ID.to_owned()).or_insert(RuntimeDefault {
            foreground: Color::Ansi(231),
            background: Color::Ansi(OXNET_CHIP),
        });
    }
    base.offers=placements.to_vec();
    if !placements.is_empty() {
        base.groups.clear();
        for placement in placements {if !base.groups.contains(&placement.group) {base.groups.push(placement.group.clone());}}
    }
    let mut snapshot=lib_presentation::resolve(&base,&captured.layers,&captured.device).map_err(|error|error.to_string())?;
    let facts_revision=lib_presentation::revision(format!("{:?}\n{placements:?}",base.runtimes).as_bytes());
    for (id,badge) in &mut snapshot.runtimes {
        for (color,source,field) in [(&mut badge.background,"runtime catalog","chip"),(&mut badge.foreground,"native runtime badge default","foreground")] {
            if color.origin.layer==LayerKind::Base {
                color.origin.source=if field=="chip" && runtimes.by_id(id).is_some_and(|runtime| default_chip(runtime)!=runtime.chip)
                    {"reviewed quiet badge default".into()}else{source.into()}; color.origin.revision=facts_revision.clone();
                color.origin.path=format!("/runtimes/{id}/{field}");
            }
        }
    }
    for (key,rank) in &mut snapshot.ranks {
        if rank.origin.layer==LayerKind::Base {
            rank.origin.source="terminal source placement".into();rank.origin.revision=facts_revision.clone();
            rank.origin.path=format!("/offers/{}/rank",lib_presentation::strict_json::escape(key));
        }
    }
    if snapshot.groups.origin.layer==LayerKind::Base {snapshot.groups.origin.source="terminal source groups".into();}
    Ok(snapshot)
}

pub(super) fn rejoin(mut built: Built) -> Result<Built,String> {
    built.semantic=Arc::new(resolve(&built.captured,&[])?);
    Ok(built)
}

pub(super) fn set(runtimes: Vec<RuntimeDisplay>) -> bool {
    let Ok(mut current)=RUNTIMES.write() else {return false};
    if *current==runtimes {return false;}
    *current=runtimes; drop(current);
    if let Some(built)=super::built() {
        let problem=super::CURRENT.read().ok().and_then(|value|value.as_ref().and_then(|value|value.problem.clone()));
        super::publish((*built).clone(),problem);
    }
    true
}

pub(super) fn pair(id: &str, background: u8) -> (Colour,Colour) {
    super::built().and_then(|built|built.semantic.runtimes.get(id)
        .map(|badge|(files::from_color(&badge.background.value),files::from_color(&badge.foreground.value))))
        .unwrap_or_else(|| (Colour::Index(default_chip_of(id, background)),Colour::Index(231)))
}

pub(super) fn placements(placements: &[OfferPresentation]) -> Result<Arc<Snapshot>,String> {
    let built=super::built().ok_or("native appearance has not loaded")?;
    type Entry=(String,Vec<OfferPresentation>,Arc<Snapshot>);
    static CACHE:OnceLock<Mutex<VecDeque<Entry>>>=OnceLock::new();
    let cache=CACHE.get_or_init(Mutex::default);
    if let Some(snapshot)=cache.lock().ok().and_then(|cache|cache.iter().find(|(revision,offers,_)|
        revision==&built.semantic.revision && offers==placements).map(|(_,_,snapshot)|snapshot.clone())) {return Ok(snapshot);}
    let snapshot=Arc::new(resolve(&built.captured,placements)?);
    if let Ok(mut cache)=cache.lock() {
        if cache.len()>=8 {cache.pop_front();}
        cache.push_back((built.semantic.revision.clone(),placements.to_vec(),snapshot.clone()));
    }
    Ok(snapshot)
}

