use serde_json::{json,Value};

pub(crate) fn parse(input:&str)->Result<(&'static str,Option<Value>),String> {
    let input=input.trim();
    if input.is_empty()||input=="status" {return Ok(("status",None));}
    if input=="stop" {return Ok(("stop",None));}
    let split=input.find(char::is_whitespace).unwrap_or(input.len());
    let (bound,rest)=input.split_at(split);
    let (count,duration)=if let Some(number)=bound.strip_suffix('s') {
        (None,Some(number.parse::<u64>().map_err(|_|"invalid duration")?))
    } else if let Some(number)=bound.strip_suffix('m') {
        (None,Some(number.parse::<u64>().ok().and_then(|n|n.checked_mul(60)).ok_or("invalid duration")?))
    } else if let Some(number)=bound.strip_suffix('h') {
        (None,Some(number.parse::<u64>().ok().and_then(|n|n.checked_mul(3600)).ok_or("invalid duration")?))
    } else {(Some(bound.parse::<u32>().map_err(|_|"use a count or duration such as 3, 30s, 5m or 1h")?),None)};
    if count.is_some_and(|n|!(1..=1000).contains(&n))||duration.is_some_and(|n|!(1..=86400).contains(&n)) {
        return Err("loop bounds are 1..1000 continuations or 1..86400 seconds".into());
    }
    let rest=rest.trim_start();
    let condition=if rest.is_empty(){Value::Null}else{
        let split=rest.find(char::is_whitespace).ok_or("condition command required")?;
        let mode=match &rest[..split]{"--while"=>"while","--until"=>"until",_=>return Err("use --while or --until followed by a shell command".into())};
        let command=rest[split..].trim();
        let command=if command.len()>=2&&((command.starts_with('\'')&&command.ends_with('\'')&&!command[1..command.len()-1].contains('\''))
            ||(command.starts_with('"')&&command.ends_with('"')&&!command[1..command.len()-1].contains('"'))) {
                &command[1..command.len()-1]
            }else{command};
        if command.trim().is_empty()||command.len()>16*1024{return Err("condition must contain 1..16384 bytes".into());}
        json!({"mode":mode,"command":command})
    };
    Ok(("start",Some(json!({"count":count,"durationSeconds":duration,"condition":condition}))))
}

