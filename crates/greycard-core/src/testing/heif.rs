//! A HEIF's head made of boxes alone, with no picture in it: enough
//! for the `colr` reader, a listing's PQ/HLG check, and a stub `.hif`
//! another crate's tests put in a folder.

/// PQ (SMPTE ST 2084), an nclx transfer code point.
pub const PQ: u16 = 16;
/// HLG (ARIB STD-B67), an nclx transfer code point.
pub const HLG: u16 = 18;

/// One ISO base media box: its size, its type, and `body`.
pub fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(body);
    out
}

/// A HEIF's head with a primary item (id 7) and another (id 8).
/// The other has a PQ `colr`; the primary has an `ispe` and then
/// the `colr` the code points say, or no `colr` for `None`.
pub fn head(nclx: Option<(u16, u16, u16)>) -> Vec<u8> {
    let colr = |(p, t, m): (u16, u16, u16)| {
        let mut body = b"nclx".to_vec();
        for v in [p, t, m] {
            body.extend(v.to_be_bytes());
        }
        body.push(0x80);
        boxed(b"colr", &body)
    };
    let mut ipco = boxed(b"ispe", &[0; 12]);
    ipco.extend(colr((9, PQ, 9)));
    // Version 0, flags 0, two entries: item 8 has property 2; item
    // 7 has the `ispe` and, if it has one, a `colr` after the other's.
    let mut ipma = vec![0, 0, 0, 0, 0, 0, 0, 2];
    ipma.extend([0, 8, 1, 2]);
    match nclx {
        Some(code_points) => {
            ipco.extend(colr(code_points));
            ipma.extend([0, 7, 2, 1, 3]);
        }
        None => ipma.extend([0, 7, 1, 1]),
    }
    let mut iprp = boxed(b"ipco", &ipco);
    iprp.extend(boxed(b"ipma", &ipma));
    let mut meta = vec![0; 4];
    meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0, 7]));
    meta.extend(boxed(b"iprp", &iprp));
    let mut file = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
    file.extend(boxed(b"meta", &meta));
    file
}
