//! Pure-Rust SHA-256 and HMAC-SHA256 for the Wi-Fi handshake v2.
//!
//! Matches `WifiHandshake.kt` on Android and `QCryptographicHash::Sha256` /
//! `QMessageAuthenticationCode` in `wificlient.cpp` on desktop, with no
//! external crypto dependency.

pub const VERSION: u8 = 2;
pub const NONCE_SIZE: usize = 16;
pub const MAC_SIZE: usize = 32;
pub const MAGIC: &[u8; 4] = b"INKB";
pub const PROBE_SIZE: usize = 14; // MAGIC(4) + version(1) + 'Q'/'A'(1) + token(8)

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
    0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
    0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
    0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
    0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
    0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; MAC_SIZE] {
    let key_block: [u8; 64] = if key.len() > 64 {
        let hashed = sha256(key);
        let mut block = [0u8; 64];
        block[..32].copy_from_slice(&hashed);
        block
    } else {
        let mut block = [0u8; 64];
        block[..key.len()].copy_from_slice(key);
        block
    };

    let mut inner = [0u8; 64];
    let mut outer = [0u8; 64];
    for i in 0..64 {
        inner[i] = key_block[i] ^ 0x36;
        outer[i] = key_block[i] ^ 0x5c;
    }

    let mut inner_msg = Vec::with_capacity(64 + data.len());
    inner_msg.extend_from_slice(&inner);
    inner_msg.extend_from_slice(data);
    let inner_hash = sha256(&inner_msg);

    let mut outer_msg = [0u8; 96];
    outer_msg[..64].copy_from_slice(&outer);
    outer_msg[64..].copy_from_slice(&inner_hash);
    sha256(&outer_msg)
}

#[inline]
pub fn proof(password: &str, role: &[u8], tablet_nonce: &[u8], pc_nonce: &[u8]) -> [u8; MAC_SIZE] {
    let mut data = Vec::with_capacity(role.len() + tablet_nonce.len() + pc_nonce.len());
    data.extend_from_slice(role);
    data.extend_from_slice(tablet_nonce);
    data.extend_from_slice(pc_nonce);
    hmac_sha256(password.as_bytes(), &data)
}

#[inline]
pub fn pc_proof(password: &str, tablet_nonce: &[u8], pc_nonce: &[u8]) -> [u8; MAC_SIZE] {
    proof(password, b"pc", tablet_nonce, pc_nonce)
}

#[inline]
pub fn tablet_proof(password: &str, tablet_nonce: &[u8], pc_nonce: &[u8]) -> [u8; MAC_SIZE] {
    proof(password, b"tablet", tablet_nonce, pc_nonce)
}

#[inline]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn is_discovery_question(data: &[u8]) -> bool {
    data.len() == PROBE_SIZE && &data[..4] == MAGIC && data[5] == b'Q'
}

/// In-place conversion of a discovery question into its answer.
pub fn make_discovery_answer(data: &mut [u8]) -> bool {
    if !is_discovery_question(data) {
        return false;
    }
    data[4] = VERSION;
    data[5] = b'A';
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hmac_rfc4231_case1() {
        let key = [0x0bu8; 20];
        let mac = hmac_sha256(&key, b"Hi There");
        assert_eq!(
            hex(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn hmac_long_key() {
        let key = [0xaau8; 131];
        let mac = hmac_sha256(&key, b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(
            hex(&mac),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn proofs_are_role_separated() {
        let t = [1u8; NONCE_SIZE];
        let p = [2u8; NONCE_SIZE];
        assert_ne!(pc_proof("secret", &t, &p), tablet_proof("secret", &t, &p));
        assert!(constant_time_eq(
            &pc_proof("secret", &t, &p),
            &proof("secret", b"pc", &t, &p)
        ));
    }

    #[test]
    fn discovery_answer() {
        let mut q = [0u8; PROBE_SIZE];
        q[..4].copy_from_slice(MAGIC);
        q[5] = b'Q';
        assert!(is_discovery_question(&q));
        assert!(make_discovery_answer(&mut q));
        assert_eq!(q[4], VERSION);
        assert_eq!(q[5], b'A');
        assert!(!make_discovery_answer(&mut q));
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}
