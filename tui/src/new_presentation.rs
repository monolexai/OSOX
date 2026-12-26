use crate::terminal_source::{Offer,OfferPresentation,TerminalSource};
use crate::new_source_order::{source_owned,preserve_source_order};
use lib_presentation::resolve::{LayerKind,Snapshot};
use std::sync::Arc;

pub(crate) struct Projection {
    pub order:Vec<usize>,
    pub snapshot:Option<Arc<Snapshot>>,
    pub problem:Option<String>,
    pub configured:bool,
}

pub(crate) fn placements(placements: &[Option<OfferPresentation>]) -> Projection {
    placements_in_source_order(placements,&(0..placements.len()).collect::<Vec<_>>())
}

pub(crate) fn placements_in_source_order(placements: &[Option<OfferPresentation>], source_order: &[usize]) -> Projection {
    let identity=(0..placements.len()).collect();
    let fallback=|problem| Projection {order:identity,snapshot:None,problem:Some(problem),configured:false};
    if source_order.len()!=placements.len() {return fallback("Source New order is invalid".into());}
    let Some(placements)=placements.iter().cloned().collect::<Option<Vec<_>>>() else {
        return fallback("Source has no complete stable New descriptors; its original order is retained".into());
    };
    if let Err(error)=lib_presentation::navigation::order(&placements,&[],&Default::default()) {return fallback(error.to_string());}
    match crate::theme::placement_projection(&placements) {
        Ok(snapshot)=> {
            let explicit=|origin:&lib_presentation::resolve::Origin|origin.layer>=LayerKind::User && !origin.reset;
            let configured=explicit(&snapshot.groups.origin) || snapshot.ranks.values().any(|rank|explicit(&rank.origin));
            let mut order=if configured {snapshot.offer_order.clone()} else {(0..placements.len()).collect()};
            let groups=placements.iter().map(|placement|placement.group.as_deref()).collect::<Vec<_>>();
            preserve_source_order(&mut order, &groups, source_order);
            Projection {order,snapshot:Some(snapshot),problem:None,configured}
        }
        Err(error)=>fallback(error),
    }
}

pub(crate) fn source(source: &dyn TerminalSource, offers: &[Offer]) -> Projection {
    placements(&offers.iter().map(|offer|source.offer_presentation(&offer.name)).collect::<Vec<_>>())
}

pub(crate) fn ordered(source: &dyn TerminalSource, offers: Vec<Offer>) -> Vec<Offer> {
    let projection=self::source(source,&offers);
    projection.order.into_iter().map(|index|offers[index].clone()).collect()
}

pub(crate) fn host_key(name: &str) -> String {
    format!("host:{}",name.replace('%',"%25").replace('/',"%2f").replace('\\',"%5c"))
}

pub(crate) fn hosts<T:Clone>(hosts: Vec<(String,T)>) -> Vec<(String,T)> {
    let descriptors=hosts.iter().enumerate().map(|(index,(name,_))|Some(OfferPresentation {
        key:host_key(name),group:Some("hosts".into()),rank:u16::try_from(index).unwrap_or(u16::MAX),
    })).collect::<Vec<_>>();
    placements(&descriptors).order.into_iter().map(|index|hosts[index].clone()).collect()
}

pub(crate) fn configuration(rows:&[(String,Option<OfferPresentation>)]) -> (Vec<crate::selector::Item>,String) {
    configuration_in_source_order(rows,&(0..rows.len()).collect::<Vec<_>>())
}

pub(crate) fn configuration_in_source_order(rows:&[(String,Option<OfferPresentation>)],source_order:&[usize]) -> (Vec<crate::selector::Item>,String) {
    let projection=placements_in_source_order(&rows.iter().map(|(_,descriptor)|descriptor.clone()).collect::<Vec<_>>(),source_order);
    let mut detail=vec![format!("New order\nCompact policy: {:?}\nRanks use stable source placement ids. Blank in the rank editor restores the source default. A preference cannot add an offer or change its availability.",crate::theme::compact_policy())];
    if let Some(problem)=&projection.problem {detail.push(problem.clone());}
    let items=projection.order.iter().map(|&index| {
        let (label,descriptor)=&rows[index];
        let rank=descriptor.as_ref().and_then(|descriptor|projection.snapshot.as_ref()?.ranks.get(&descriptor.key));
        let owned=descriptor.as_ref().is_some_and(|descriptor|source_owned(descriptor.group.as_deref()));
        let editable=descriptor.is_some() && projection.snapshot.is_some() && !owned;
        if let Some(descriptor)=descriptor {
            if owned {
                detail.push(format!("{label}\n  placement: {}\n  group: {:?}\n  order: source-owned; individual viewer ranks do not apply",descriptor.key,descriptor.group));
            } else {
                detail.push(format!("{label}\n  placement: {}\n  group: {:?}\n  source rank: {}\n  effective rank: {:?}\n  source: {:?}",descriptor.key,descriptor.group,descriptor.rank,rank.map(|rank|rank.value),rank.map(|rank|&rank.origin)));
            }
        } else {detail.push(format!("{label}\n  original source order; this source has no stable placement descriptor"));}
        crate::selector::Item {label:label.clone(),value:if editable {format!("appearance-rank:{}",descriptor.as_ref().unwrap().key)} else {"appearance-new-inspect".into()},
            description:if owned {"source-owned order · Inspect".into()} else {rank.map_or_else(||"source order · Inspect".into(),|rank|format!("rank {} · {}",rank.value,if rank.origin.layer>=LayerKind::User && !rank.origin.reset {"user"} else {"source default"}))},
            help:descriptor.as_ref().map_or_else(||"Stable ordering is unavailable from this source".into(),|descriptor|descriptor.key.clone()),..Default::default()}
    }).collect();
    if let Some(snapshot)=projection.snapshot {detail.extend(snapshot.diagnostics.iter().filter(|diagnostic|diagnostic.path.starts_with("/navigation")).map(ToString::to_string));}
    (items,detail.join("\n\n"))
}

