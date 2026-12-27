from pathlib import Path
p=Path(__file__).parent/'codec.rs';s=p.read_text(encoding='utf-8')
old='''fn cbor_read(b: &[u8], pos: &mut usize, depth: u8) -> Option<Cbor> {
    if depth > 12 { return None }'''
new='''fn cbor_read(b: &[u8], pos: &mut usize, depth: u8) -> Option<Cbor> {
    cbor_read_mode(b,pos,depth,false)
}
fn cbor_read_mode(b:&[u8],pos:&mut usize,depth:u8,strict:bool)->Option<Cbor>{
    if depth > 12 { return None }'''
assert old in s;s=s.replace(old,new,1)
s=s.replace('if major == 2 { Some(Cbor::Bytes(slice.to_vec())) } else { Some(Cbor::Text(String::from_utf8_lossy(slice).to_string())) }','if major == 2 { Some(Cbor::Bytes(slice.to_vec())) } else if strict { Some(Cbor::Text(std::str::from_utf8(slice).ok()?.to_string())) } else { Some(Cbor::Text(String::from_utf8_lossy(slice).to_string())) }',1)
s=s.replace('for _ in 0..len.min(64) { items.push(cbor_read(b, pos, depth + 1)?); }','let count=if strict { if len>b.len().saturating_sub(*pos) as u64{return None;} len }else{len.min(64)};\n            for _ in 0..count { items.push(cbor_read_mode(b,pos,depth+1,strict)?); }',1)
s=s.replace('''for _ in 0..len.min(64) {
                let k = cbor_read(b, pos, depth + 1)?;
                let v = cbor_read(b, pos, depth + 1)?;''','''let count=if strict { if len>(b.len().saturating_sub(*pos)/2) as u64{return None;} len }else{len.min(64)};
            for _ in 0..count {
                let k = cbor_read_mode(b,pos,depth+1,strict)?;
                let v = cbor_read_mode(b,pos,depth+1,strict)?;''',1)
s=s.replace('        _ => Some(Cbor::Other),\n    }\n}\n\nfn cbor_get','        7 => Some(Cbor::Other),\n        _ if strict => None,\n        _ => Some(Cbor::Other),\n    }\n}\n\nfn cbor_get',1)
s=s.replace('matches!(cbor_read(b,&mut pos,0),Some(Cbor::Map(_))) && pos==b.len()','matches!(cbor_read_mode(b,&mut pos,0,true),Some(Cbor::Map(_))) && pos==b.len()',1)
# Add failure where old capped loop can mistake oversized declaration for complete.
needle='pub fn decode_color_cbor(b: &[u8]) -> Option<Rgb> {'
# no test inside function; tests append standalone module
s+='''
#[cfg(test)]
mod scoped_lamp_wire_tests {
    use super::*;
    #[test]fn declared_container_count_cannot_be_silently_truncated(){
        // a1 64'lamp' a2 64'name' 65'other' 65'param' 98 41 (65 items), only 64 present
        let mut lamp=b"\\xa1dlamp\\xa2dnameeothereparam\\x98\\x41".to_vec();
        lamp.extend(std::iter::repeat(0u8).take(64));
        assert!(!complete_profile_lamp_if_recognized(&lamp));
        lamp.push(0);
        assert!(complete_profile_lamp_if_recognized(&lamp));
    }
}
'''
p.write_bytes(s.encode())
