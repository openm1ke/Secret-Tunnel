//! Bounded identity of a single uncompressed DNS question, including its ID.
//! The message remains unchanged, including IDs and authentication records.
pub fn question_key(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 12 || payload[4..6] != [0, 1] {
        return None;
    }
    let mut at = 12;
    let mut key = payload[..2].to_vec();
    loop {
        let length = *payload.get(at)? as usize;
        at += 1;
        if length > 63 || at - 12 + length > 255 {
            return None;
        }
        key.push(length as u8);
        if length == 0 {
            break;
        }
        key.extend(
            payload
                .get(at..at + length)?
                .iter()
                .map(u8::to_ascii_lowercase),
        );
        at += length;
    }
    key.extend_from_slice(payload.get(at..at + 4)?);
    Some(key)
}
