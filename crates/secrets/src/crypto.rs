//! How a secret travels over the bus: `dh-ietf1024-sha256-aes128-cbc-pkcs7`, the only encryption that the specification of the Secret Service
//! knows. It keeps secrets out of messages that somebody records, such as `dbus-monitor` or a report about a crash. It doesn't say who the other
//! side is: whoever answers under the name of the keyring gets what is meant for it.
use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use hkdf::Hkdf;
use num_bigint_dig::BigUint;
use sha2::Sha256;
use zeroize::Zeroizing;

pub const ALGORITHM: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
const BLOCK: usize = 16;
/// "Second Oakley Group" of RFC 2409. Its generator is 2.
const PRIME: [u8; 128] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC9, 0x0F, 0xDA, 0xA2, 0x21, 0x68, 0xC2, 0x34, 0xC4, 0xC6, 0x62, 0x8B, 0x80, 0xDC, 0x1C,
    0xD1, 0x29, 0x02, 0x4E, 0x08, 0x8A, 0x67, 0xCC, 0x74, 0x02, 0x0B, 0xBE, 0xA6, 0x3B, 0x13, 0x9B, 0x22, 0x51, 0x4A, 0x08, 0x79, 0x8E, 0x34,
    0x04, 0xDD, 0xEF, 0x95, 0x19, 0xB3, 0xCD, 0x3A, 0x43, 0x1B, 0x30, 0x2B, 0x0A, 0x6D, 0xF2, 0x5F, 0x14, 0x37, 0x4F, 0xE1, 0x35, 0x6D, 0x6D,
    0x51, 0xC2, 0x45, 0xE4, 0x85, 0xB5, 0x76, 0x62, 0x5E, 0x7E, 0xC6, 0xF4, 0x4C, 0x42, 0xE9, 0xA6, 0x37, 0xED, 0x6B, 0x0B, 0xFF, 0x5C, 0xB6,
    0xF4, 0x06, 0xB7, 0xED, 0xEE, 0x38, 0x6B, 0xFB, 0x5A, 0x89, 0x9F, 0xA5, 0xAE, 0x9F, 0x24, 0x11, 0x7C, 0x4B, 0x1F, 0xE6, 0x49, 0x28, 0x66,
    0x51, 0xEC, 0xE6, 0x53, 0x81, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

/// Our half of the agreement on a key.
pub struct Half(Zeroizing<BigUint>);

impl Half {
    pub fn new() -> Result<Half, String> {
        Ok(Half(BigUint::from_bytes_be(&*random::<32>()?).into()))
    }
    /// What the other side gets to know.
    pub fn public(&self) -> Vec<u8> {
        BigUint::from(2u8).modpow(&self.0, &BigUint::from_bytes_be(&PRIME)).to_bytes_be()
    }
    /// Together with what the other side sent. None when that is no number of this group, or one that makes a key anybody can guess.
    pub fn key(&self, theirs: &[u8]) -> Option<Key> {
        if theirs.len() > PRIME.len() {
            return None;
        }
        let (prime, theirs) = (BigUint::from_bytes_be(&PRIME), BigUint::from_bytes_be(theirs));
        if theirs < BigUint::from(2u8) || theirs > &prime - 2u8 {
            return None;
        }
        let shared = Zeroizing::new(theirs.modpow(&self.0, &prime));
        let short = Zeroizing::new(shared.to_bytes_be());
        // Always as long as the prime, with zeros in front.
        let mut long = Zeroizing::new([0; PRIME.len()]);
        long[PRIME.len() - short.len()..].copy_from_slice(&short);
        let mut key = Zeroizing::new([0; BLOCK]);
        Hkdf::<Sha256>::new(None, &*long).expand(&[], &mut *key).ok()?;
        Some(Key(key))
    }
}

/// For as long as the connection lives.
pub struct Key(Zeroizing<[u8; BLOCK]>);

impl Key {
    /// The number that makes each message a different one, and what is encrypted.
    pub fn encrypt(&self, text: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
        let iv = random::<BLOCK>()?;
        let mut data = Zeroizing::new(vec![0; text.len() + BLOCK]);
        data[..text.len()].copy_from_slice(text.as_bytes());
        let cipher = cbc::Encryptor::<Aes128>::new(&(*self.0).into(), &(*iv).into());
        let encrypted = cipher.encrypt_padded::<Pkcs7>(&mut data, text.len()).map_err(|_| "a secret can't be encrypted")?;
        Ok((iv.to_vec(), encrypted.to_vec()))
    }
    /// None for what wasn't encrypted with this key, or isn't text.
    pub fn decrypt(&self, iv: &[u8], data: &[u8]) -> Option<Zeroizing<String>> {
        let iv: [u8; BLOCK] = iv.try_into().ok()?;
        let mut data = Zeroizing::new(data.to_vec());
        let cipher = cbc::Decryptor::<Aes128>::new(&(*self.0).into(), &iv.into());
        let text = cipher.decrypt_padded::<Pkcs7>(&mut data).ok()?;
        Some(Zeroizing::new(std::str::from_utf8(text).ok()?.into()))
    }
}

pub fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>, String> {
    let mut bytes = Zeroizing::new([0; N]);
    getrandom::fill(&mut *bytes).map_err(|_| "the system gives no random numbers")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_find_the_same_key() {
        let (we, they) = (Half::new().unwrap(), Half::new().unwrap());
        let (ours, theirs) = (we.key(&they.public()).unwrap(), they.key(&we.public()).unwrap());
        let long = "ä".repeat(5000);
        for text in ["", "abc", "exactly 16 bytes", &long] {
            let (iv, data) = ours.encrypt(text).unwrap();
            assert_eq!(theirs.decrypt(&iv, &data).unwrap().as_str(), text);
            assert!(text.is_empty() || !data.windows(text.len()).any(|part| part == text.as_bytes()));
            assert_ne!(ours.encrypt(text).unwrap(), (iv, data), "never the same twice");
        }
    }

    /// The numbers from the tests of oo7 (MIT), another implementation of the same specification.
    #[test]
    fn agrees_with_others() {
        let key = Key([132, 3, 113, 222, 81, 209, 49, 43, 81, 232, 243, 46, 1, 103, 184, 42].into());
        let iv = [78, 82, 67, 158, 214, 102, 48, 109, 84, 107, 94, 54, 225, 29, 186, 246];
        let data = [241, 233, 175, 173, 142, 44, 63, 240, 77, 154, 211, 233, 217, 170, 49, 142];
        assert_eq!(key.decrypt(&iv, &data).unwrap().as_str(), "some data");
        // 179² and this exponent share a number that begins with a zero, which has to be kept.
        let exponent = [
            41, 20, 63, 236, 246, 132, 109, 70, 172, 121, 45, 66, 129, 21, 247, 91, 96, 217, 56, 201, 205, 56, 17, 178, 202, 81, 71, 104, 233,
            89, 87, 32, 88, 146, 107, 224, 56, 103, 111, 74, 143, 80, 170, 40, 5, 52, 48, 90, 75, 71, 193, 224, 222, 57, 91, 81, 66, 1, 6, 88,
            137, 66, 102, 207, 55, 95, 67, 92, 140, 227, 242, 153, 185, 195, 89, 236, 146, 242, 88, 215, 1, 7, 135, 254, 85, 165, 236, 110, 22,
            79, 107, 254, 149, 164, 243, 94, 129, 198, 45, 208, 132, 166, 0, 153, 243, 160, 255, 188, 59, 216, 99, 221, 85, 162, 116, 210, 160,
            117, 201, 39, 179, 123, 107, 8, 242, 139, 207, 250,
        ];
        let half = Half(BigUint::from_bytes_be(&exponent).into());
        assert_eq!(*half.key(&[125, 41]).unwrap().0, [45, 9, 43, 36, 239, 251, 6, 77, 119, 146, 59, 198, 169, 6, 54, 11]);
    }

    #[test]
    fn nonsense_from_the_other_side() {
        let half = Half::new().unwrap();
        let mut almost = PRIME;
        almost[127] -= 1;
        for bad in [&[][..], &[0], &[1], &[0; 128], &PRIME, &almost, &[0xFF; 128], &[7; 129], &[7; 1 << 20]] {
            assert!(half.key(bad).is_none(), "{} bytes", bad.len());
        }
        let key = half.key(&[7]).unwrap();
        let (iv, data) = key.encrypt("abc").unwrap();
        for (iv, data) in [(&iv[..15], &data[..]), (&[], &data), (&iv, &[]), (&iv, &data[..15]), (&iv, &[0; 17]), (&[9; 16], &[9; 48])] {
            assert!(key.decrypt(iv, data).is_none(), "{} {}", iv.len(), data.len());
        }
        assert!(half.key(&[8]).unwrap().decrypt(&iv, &data).is_none_or(|text| text.as_str() != "abc"));
    }
}
