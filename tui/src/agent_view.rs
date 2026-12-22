use serde_json::Value;
fn text(v:&Value,key:&str)->String {
    match &v[key] {
        Value::String(s)=>s.chars().take(256).flat_map(char::escape_default).collect(),
        Value::Number(n)=>n.to_string(),Value::Bool(b)=>b.to_string(),_=>"unobserved".into(),
    }
}
pub(crate) fn rows(id:&str,value:&Value)->Vec<String> {
    let state=if value["state"].is_object(){&value["state"]}else{value};
    vec![
        format!("{} {} relation=child status={} closed={} placement={} ({})",
            text(value,"depth_label"),text(value,"address"),text(state,"status"),text(state,"closed"),text(value,"executor"),
            id.chars().take(128).flat_map(char::escape_default).collect::<String>()),
        format!("  parent={} root={} depth={} attempt={} custody_uncertain={}",
            text(value,"parent_id"),text(value,"root_id"),text(value,"depth"),
            if value["attempt_id"].is_null(){text(state,"attempt_id")}else{text(value,"attempt_id")},text(value,"custody_uncertain")),
        format!("  recorded pid={} execution_pid={} liveness=not_checked",text(value,"pid"),text(value,"execution_pid")),
    ]
}
