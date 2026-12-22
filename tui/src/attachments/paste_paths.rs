use std::path::{Path,PathBuf};

pub(crate) struct MediaPath {pub reference:String,pub image:bool,pub name:String}

pub(crate) fn recognize(text:&str,cwd:Option<&Path>)->Option<Vec<MediaPath>> {
    let text=text.trim();
    if text.is_empty()||text.len()>16*1024||text.chars().any(|ch|ch.is_control()&&!ch.is_whitespace()){return None;}
    let parsed=split(text).and_then(|parts| {
        if parts.is_empty(){return None;}
        parts.iter().map(|part|media(part,cwd)).collect::<Option<Vec<_>>>()
    });
    if parsed.is_some(){return parsed;}
    if Path::new(text).is_absolute() {media(text,None).map(|path|vec![path])}else{None}
}

fn media(text:&str,cwd:Option<&Path>)->Option<MediaPath> {
    let path=Path::new(text);
    let path=if path.is_absolute(){path.to_owned()}else{
        let cwd=cwd?;cwd.join(path)
    };
    let extension=path.extension()?.to_str()?.to_ascii_lowercase();
    let image=matches!(extension.as_str(),"png"|"jpg"|"jpeg"|"gif"|"webp"|"bmp"|"tif"|"tiff"|"heic"|"heif"|"avif");
    if !image&&!matches!(extension.as_str(),"mp4"|"mov"|"webm"|"mkv"|"avi"|"m4v"){return None;}
    if !std::fs::metadata(&path).ok()?.is_file(){return None;}
    let path:PathBuf=path.canonicalize().ok()?;
    let name=path.file_name()?.to_string_lossy().into_owned();
    let path=path.to_str()?;
    Some(MediaPath{reference:format!("@{}",serde_json::to_string(path).ok()?),image,name})
}

fn split(text:&str)->Option<Vec<String>> {
    let mut words=Vec::new();let mut word=String::new();let mut quote=None;let mut escape=false;
    for ch in text.chars() {
        if escape {word.push(ch);escape=false;continue;}
        if ch=='\\'&&quote!=Some('\'') {escape=true;continue;}
        if let Some(active)=quote {
            if ch==active {quote=None;}else{word.push(ch);}
        } else if matches!(ch,'\''|'"') {quote=Some(ch);}
        else if ch.is_whitespace() {if !word.is_empty(){words.push(std::mem::take(&mut word));}}
        else {word.push(ch);}
    }
    if escape||quote.is_some(){return None;}
    if !word.is_empty(){words.push(word);}
    Some(words)
}

