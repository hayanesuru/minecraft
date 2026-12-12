use core::str::from_utf8_unchecked;
use haya_nbt::StringTag;
use haya_protocol::profile::{Property, PropertyMap};
use mser::{Error, Read as _, Reader};
use uuid::Uuid;

pub struct HasJoined {
    pub id: Uuid,
    pub name: StringTag,
    pub properties: PropertyMap,
    pub profile_actions: Vec<StringTag>,
}

pub struct HasJoinedCallback {
    pub resp: Option<HasJoined>,
    pub id: u64,
}

#[derive(Clone, Copy)]
enum Type {
    Id,
    Name,
    Properties,
    ProfileActions,
}

#[derive(Clone, Copy)]
enum TypeProperty {
    Name,
    Value,
    Signature,
}

pub fn decode(s: &str) -> Result<HasJoined, Error> {
    let r = &mut Reader::new(s.as_bytes());
    skip_ws(r);
    let mut id: Option<Uuid> = None;
    let mut name: Option<StringTag> = None;
    let mut profile_actions: Vec<StringTag> = Vec::new();
    let mut properties = PropertyMap(Vec::new());
    if b'{' != u8::read(r)? {
        return Err(Error);
    }
    loop {
        skip_ws(r);
        let k = match expect_str(r)? {
            "id" => Type::Id,
            "name" => Type::Name,
            "properties" => Type::Properties,
            "profileActions" => Type::ProfileActions,
            _ => return Err(Error),
        };
        unsafe { r.advance(1) }
        skip_ws(r);
        if b':' != u8::read(r)? {
            return Err(Error);
        }
        skip_ws(r);
        match k {
            Type::Id => {
                match Uuid::parse_str(expect_str(r)?) {
                    Ok(x) => id = Some(x),
                    Err(_) => return Err(Error),
                }
                unsafe { r.advance(1) }
            }
            Type::Name => {
                name = Some(StringTag::from_utf8(expect_str(r)?));
                unsafe { r.advance(1) }
            }
            Type::Properties => 'a: {
                if b'[' != u8::read(r)? {
                    return Err(Error);
                }
                skip_ws(r);
                match u8::read(r)? {
                    b'{' => {}
                    b']' => break 'a,
                    _ => return Err(Error),
                }
                skip_ws(r);
                loop {
                    let mut name1: Option<StringTag> = None;
                    let mut value: Option<StringTag> = None;
                    let mut signature: Option<StringTag> = None;
                    loop {
                        let k1 = match expect_str(r)? {
                            "name" => TypeProperty::Name,
                            "value" => TypeProperty::Value,
                            "signature" => TypeProperty::Signature,
                            _ => return Err(Error),
                        };
                        unsafe { r.advance(1) }
                        skip_ws(r);
                        if b':' != u8::read(r)? {
                            return Err(Error);
                        }
                        skip_ws(r);
                        match k1 {
                            TypeProperty::Name => {
                                name1 = Some(StringTag::from_utf8(expect_str(r)?));
                                unsafe { r.advance(1) }
                            }
                            TypeProperty::Value => {
                                value = Some(StringTag::from_utf8(expect_str(r)?));
                                unsafe { r.advance(1) }
                            }
                            TypeProperty::Signature => {
                                signature = Some(StringTag::from_utf8(expect_str(r)?));
                                unsafe { r.advance(1) }
                            }
                        }
                        skip_ws(r);
                        match u8::read(r)? {
                            b',' => skip_ws(r),
                            b'}' => {
                                properties.0.push(Property {
                                    name: match name1 {
                                        Some(x) => x,
                                        None => return Err(Error),
                                    },
                                    value: match value {
                                        Some(x) => x,
                                        None => return Err(Error),
                                    },
                                    signature,
                                });
                                skip_ws(r);
                                break;
                            }
                            _ => return Err(Error),
                        }
                    }
                    match u8::read(r)? {
                        b',' => {
                            skip_ws(r);
                            match u8::read(r)? {
                                b'{' => skip_ws(r),
                                _ => return Err(Error),
                            }
                        }
                        b']' => break,
                        _ => return Err(Error),
                    }
                }
            }
            Type::ProfileActions => 'a: {
                if b'[' != u8::read(r)? {
                    return Err(Error);
                }
                skip_ws(r);
                if b']' == r.peek_byte()? {
                    unsafe { r.advance(1) }
                    break 'a;
                }
                loop {
                    profile_actions.push(StringTag::from_utf8(expect_str(r)?));
                    unsafe { r.advance(1) }
                    skip_ws(r);
                    match u8::read(r)? {
                        b',' => skip_ws(r),
                        b']' => break,
                        _ => return Err(Error),
                    }
                }
            }
        }
        skip_ws(r);
        match u8::read(r)? {
            b',' => (),
            b'}' => {
                break Ok(HasJoined {
                    id: match id {
                        Some(x) => x,
                        None => return Err(Error),
                    },
                    name: match name {
                        Some(x) => x,
                        None => return Err(Error),
                    },
                    properties,
                    profile_actions,
                });
            }
            _ => break Err(Error),
        }
    }
}

fn skip_ws(s: &mut Reader) {
    while let Ok(b'\t' | b' ' | b'\r' | b'\n') = s.peek_byte() {
        unsafe { s.advance(1) }
    }
}

fn expect_str<'a>(r: &mut Reader<'a>) -> Result<&'a str, Error> {
    if b'"' != u8::read(r)? {
        return Err(Error);
    }
    let ptr = r.memchr(b'"');
    if r.end_from(ptr) {
        return Err(Error);
    }
    Ok(unsafe { from_utf8_unchecked(r.read_slice_from(ptr)) })
}
//
// pub fn escaped_string(s: &str, w: &mut String) {
//     let mut start = 0;
//     let mut cur = 0;
//     let n = s.as_bytes();
//
//     while let Some(&byte) = n.get(cur) {
//         let esc = char_width_escaped(byte);
//         if esc <= 4 {
//             cur += esc as usize;
//             continue;
//         }
//         unsafe {
//             w.push_str(from_utf8_unchecked(n.get_unchecked(start..cur)));
//             if esc == 0xff {
//                 let (d1, d2) = haya_str::u8_to_hex(byte);
//                 w.push_str(from_utf8_unchecked(&[b'\\', b'u', b'0', b'0', d1,
// d2]));             } else {
//                 w.push_str(from_utf8_unchecked(&[b'\\', esc]));
//             }
//         }
//         cur += 1;
//         start = cur;
//     }
//     w.push_str(unsafe { from_utf8_unchecked(n.get_unchecked(start..)) });
// }
//
// const B: u8 = b'b'; // \x08
// const T: u8 = b't'; // \x09
// const N: u8 = b'n'; // \x0a
// const F: u8 = b'f'; // \x0c
// const R: u8 = b'r'; // \x0d
// const Q: u8 = b'"'; // \x22
// const S: u8 = b'\\'; // \x5c
// const U: u8 = 0xff; // non-printable
// const E: u8 = 0xff; // error
//
// const ESCAPE: &[u8; 256] = &[
//     U, U, U, U, U, U, U, U, B, T, N, U, F, R, U, U, // 0
//     U, U, U, U, U, U, U, U, U, U, U, U, U, U, U, U, // 1
//     1, 1, Q, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 2
//     1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 3
//     1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 4
//     1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, S, 1, 1, 1, // 5
//     1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 6
//     1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 7
//     E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, // 8
//     E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, // 9
//     E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, // A
//     E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, E, // B
//     E, E, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, // C
//     2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, // D
//     3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, // E
//     4, 4, 4, 4, 4, E, E, E, E, E, E, E, E, E, E, E, // F
// ];
//
// const fn char_width_escaped(ch: u8) -> u8 {
//     ESCAPE[ch as usize]
// }
