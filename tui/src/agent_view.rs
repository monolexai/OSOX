use serde_json::Value;
fn known(v:&Value,key:&str)->Option<String> {
    match &v[key] {
        Value::String(s)=>Some(s.chars().take(256).flat_map(char::escape_default).collect()),
        Value::Number(n)=>Some(n.to_string()),Value::Bool(b)=>Some(b.to_string()),_=>None,
    }
}
fn named(fields:&[(&str,&Value,&str)])->String {
    fields.iter().filter_map(|(name,from,key)|known(from,key).map(|value|format!("{name}={value}")))
        .collect::<Vec<_>>().join(" ")
}
pub(crate) fn rows(id:&str,value:&Value)->Vec<String> {
    let state=if value["state"].is_object(){&value["state"]}else{value};
    if let Some(task)=value["task"].as_str() {
        let short:String=id.trim_start_matches("user-").trim_start_matches("child-").chars().take(8).flat_map(char::escape_default).collect();
        let status=match state["status"].as_str().unwrap_or("unknown") {
            "closed_for_new_input"=>"closed".into(),"cancellation_requested"=>"stopping".into(),
            status if state["closed"]==true=>format!("{status}, closed"),status=>status.to_owned(),
        };
        return vec![crate::paint::safe_output(&format!("{short}  {status:9}  {task}"))];
    }
    let place=[known(value,"depth_label"),known(value,"address")].into_iter().flatten().chain([
        named(&[("status",state,"status"),("closed",state,"closed"),("placement",value,"executor")]),
        format!("({})",id.chars().take(128).flat_map(char::escape_default).collect::<String>()),
    ]).collect::<Vec<_>>().join(" ");
    let attempt=if value["attempt_id"].is_null(){state}else{value};
    let kin=named(&[("parent",value,"parent_id"),("root",value,"root_id"),("depth",value,"depth"),
        ("attempt",attempt,"attempt_id"),("custody_uncertain",value,"custody_uncertain")]);
    let process=named(&[("recorded pid",value,"pid"),("execution_pid",value,"execution_pid")]);
    std::iter::once(place).chain([kin,process].into_iter().filter(|row|!row.is_empty()).map(|row|format!("  {row}"))).collect()
}
