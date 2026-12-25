use canonical_core::presentation_facts::{
    DiagnosticSeverityV1 as Severity, DiagnosticsArrivalV1 as Arrival, DiagnosticsEvidenceV1,
    DiagnosticsStatusV1 as Status,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub(crate) struct Association {
    pub tool_call_id: Option<String>,
    pub inline: bool,
    pub origin: String,
}

pub(crate) fn association(event: &Value) -> Option<Association> {
    if event["family"] != "diagnostics" { return None; }
    Some(Association {
        tool_call_id: event.get("tool_card_id").unwrap_or(&event["tool_call_id"]).as_str()
            .filter(|id| !id.is_empty()).map(str::to_owned),
        inline: event["arrival"] == "inline" || event["placement"] == "under_file",
        origin: event["source_origin"].as_str()?.to_owned(),
    })
}

pub(crate) fn key_for_target(card: &mut Value) {
    let target=card["tool_card_id"].as_str().or_else(||card["source_origin"].as_str()).unwrap_or("");
    let identity=json!([target,card["subject"],card["arrival"]]).to_string();
    card["id"]=json!(format!("diagnostics-{:x}",Sha256::digest(identity.as_bytes())));
}

pub(crate) fn card(payload: &Value, id: &str) -> Option<Value> {
    let mut fact: DiagnosticsEvidenceV1 = serde_json::from_value(payload.clone()).ok()?;
    let rank = |severity: &Severity| match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
        Severity::Hint => 3,
        Severity::Other(_) => 4,
    };
    fact.items.sort_by(|a, b| {
        (rank(&a.severity), a.line, a.column, &a.message).cmp(&(
            rank(&b.severity),
            b.line,
            b.column,
            &b.message,
        ))
    });
    let mut seen = BTreeSet::new();
    fact.items.retain(|item| {
        seen.insert((
            item.line,
            item.column,
            item.end_line,
            item.end_column,
            item.message.clone(),
        ))
    });
    let status = match fact.status {
        Status::Clean => "clean",
        Status::Issues => "issues",
        Status::Unknown => "unknown: no language server answered",
        Status::ServerFailed => "server failed",
    };
    let mut counts = [0usize; 5];
    for item in &fact.items { counts[rank(&item.severity)] += 1; }
    let count_text = counts.into_iter().zip([("error", "errors"), ("warning", "warnings"), ("info", "info"), ("hint", "hints"), ("other", "other")])
        .filter(|(count, _)| *count > 0).map(|(count, (one, many))| format!("{count} {}",if count==1 {one}else{many}))
        .collect::<Vec<_>>().join(", ");
    let mut lines = vec![format!(
        "{}{}",
        if fact.status==Status::Issues {count_text.as_str()}else{status},
        if fact.arrival == Arrival::Late {
            " · late"
        } else {
            ""
        }
    )];
    if fact.status!=Status::Issues && !count_text.is_empty() { lines.push(count_text); }
    if let Some(server) = &fact.server { lines.push(format!("server: {server}")); }
    for item in fact.items {
        let severity = match item.severity {
            Severity::Error => "error".into(),
            Severity::Warning => "warning".into(),
            Severity::Info => "info".into(),
            Severity::Hint => "hint".into(),
            Severity::Other(value) => value,
        };
        let at = match (item.line, item.column) {
            (Some(line), Some(column)) => format!("{line}:{column}"),
            (Some(line), None) => format!("{line}"),
            (None, Some(column)) => format!("column {column}"),
            (None, None) => String::new(),
        };
        let end = match (item.end_line, item.end_column) {
            (Some(line), Some(column)) => format!("–{line}:{column}"),
            (Some(line), None) => format!("–{line}"),
            (None, Some(column)) => format!("–column {column}"),
            (None, None) => String::new(),
        };
        let at=if at.is_empty()&&end.is_empty(){String::new()}else{format!("{at}{end} ")};
        let source = item.source.as_deref().unwrap_or("");
        let code = item.code.as_deref().unwrap_or("");
        let source = if source.is_empty() { String::new() } else { format!(" [{source}]") };
        let code = if code.is_empty() { String::new() } else { format!(" ({code})") };
        lines.push(format!("{at}{severity}{source}: {}{code}", item.message));
    }
    let arrival = if fact.arrival == Arrival::Inline { "inline" } else { "late" };
    let identity = serde_json::to_vec(&(fact.tool_call_id.as_deref().filter(|id| !id.is_empty()).unwrap_or(id), &fact.path, arrival)).ok()?;
    let section_id = format!("diagnostics-{:x}", Sha256::digest(identity));
    Some(
        json!({"type":"presentation_card","id":section_id,"family":"diagnostics",
        "source_origin":id,"tool_call_id":fact.tool_call_id,"arrival":arrival,
        "verb":"Diagnostics","subject":fact.path,"body":lines.join("\n"),
        "state":match fact.status {Status::ServerFailed=>"failed",Status::Unknown=>"unknown",_=>"complete"}}),
    )
}
