const DIGITS:&[u8;32]=b"0123456789ABCDEFGHIJKLMNOPQRSTUV";

pub fn segment(mut ordinal:usize)->String {
    let mut bytes=Vec::new();
    loop {bytes.push(DIGITS[ordinal%32]);ordinal/=32;if ordinal==0{break;}}
    while bytes.len()<2 {bytes.push(b'0');}
    bytes.reverse();String::from_utf8(bytes).expect("ASCII radix32")
}

pub fn validate(address:&str)->bool {
    let mut parts=address.split('/');
    let root=parts.next().unwrap_or("");
    !root.is_empty() && root.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')
        && parts.all(|part|part.len()>=2 && (part.len()==2 || !part.starts_with('0')) && part.bytes().all(|b|DIGITS.contains(&b)))
}

pub fn child(parent:&str,ordinal:usize)->String {format!("{parent}/{}",segment(ordinal))}
pub fn depth(address:&str)->usize {address.bytes().filter(|b|*b==b'/').count()}
pub fn parent(address:&str)->Option<&str>{address.rsplit_once('/').map(|(parent,_)|parent)}
pub fn ancestor(upper:&str,lower:&str)->bool {lower.strip_prefix(upper).is_some_and(|suffix|suffix.starts_with('/'))}
pub fn same_root(a:&str,b:&str)->bool{a.split('/').next()==b.split('/').next()}
pub fn siblings(a:&str,b:&str)->bool{a!=b && parent(a).is_some() && parent(a)==parent(b)}
pub fn cousins(a:&str,b:&str)->bool{a!=b && parent(a)!=parent(b) && parent(a).and_then(parent).is_some() && parent(a).and_then(parent)==parent(b).and_then(parent)}

pub fn depth_label(depth:usize)->String {std::iter::repeat("OX").take(depth.saturating_add(1)).collect::<Vec<_>>().join("/")}

