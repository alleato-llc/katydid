//! The box structure AVIF and JPEG XL containers share: a sequence of
//! top-level boxes, each a size, a four-letter type, and a payload.

/// A top-level box: where it starts, where its payload starts, and where it
/// ends.
pub(super) struct TopBox {
    pub kind: [u8; 4],
    pub start: usize,
    pub payload: usize,
    pub end: usize,
}

impl TopBox {
    pub fn is_free(&self) -> bool {
        self.kind == *b"free"
    }
}

/// The well-formed top-level boxes of `file`, in order. A box that claims to
/// run past the end of the file ends the walk.
pub(super) fn boxes(file: &[u8]) -> Vec<TopBox> {
    let mut found = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= file.len() {
        let size32 = u32::from_be_bytes(file[pos..pos + 4].try_into().unwrap()) as u64;
        let (header, size) = match size32 {
            // 0: the box runs to the end of the file.
            0 => (8, (file.len() - pos) as u64),
            // 1: a 64-bit size follows the type.
            1 => {
                let Some(big) = file.get(pos + 8..pos + 16) else {
                    break;
                };
                (16, u64::from_be_bytes(big.try_into().unwrap()))
            }
            n => (8, n),
        };
        let Some(end) = (pos as u64)
            .checked_add(size)
            .filter(|&e| e <= file.len() as u64 && size >= header)
        else {
            break;
        };
        found.push(TopBox {
            kind: file[pos + 4..pos + 8].try_into().unwrap(),
            start: pos,
            payload: pos + header as usize,
            end: end as usize,
        });
        pos = end as usize;
    }
    found
}

/// Append a box. Sizes past 32 bits use the 64-bit form.
pub(super) fn push_box(out: &mut Vec<u8>, kind: [u8; 4], payload: &[u8]) {
    match u32::try_from(payload.len() + 8) {
        Ok(size) => {
            out.extend_from_slice(&size.to_be_bytes());
            out.extend_from_slice(&kind);
        }
        Err(_) => {
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(&kind);
            out.extend_from_slice(&(payload.len() as u64 + 16).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
}
