use super::*;

pub fn device_id(seed: &str) -> Result<Fingerprint> {
    let stripped = seed.replace(['-', ':'], "").to_ascii_lowercase();
    if !matches!(stripped.len(), 12 | 32)
        || !stripped.bytes().all(|b| b.is_ascii_hexdigit())
        || stripped
            .as_bytes()
            .chunks_exact(2)
            .all(|p| p == &stripped.as_bytes()[..2])
        || stripped.contains("0300020004000500")
        || stripped.contains("12345678")
    {
        return Err(Error::Identity);
    }
    let h = hash(stripped.as_bytes());
    let mut id = [0; 32];
    id.copy_from_slice(&h[..32]);
    Ok(id)
}
