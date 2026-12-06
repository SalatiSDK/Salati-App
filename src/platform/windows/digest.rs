//! SHA-256 through Windows CNG; no extra crate.
use crate::storage::StoreResult;
use windows::{
    Win32::Security::Cryptography::*,
    core::{PCWSTR, w},
};
pub struct Sha256 {
    algorithm: BCRYPT_ALG_HANDLE,
    hash: BCRYPT_HASH_HANDLE,
}
impl Sha256 {
    pub fn new() -> StoreResult<Self> {
        let mut value = Self {
            algorithm: BCRYPT_ALG_HANDLE::default(),
            hash: BCRYPT_HASH_HANDLE::default(),
        };
        // SAFETY: owned handles and the fixed SHA256 provider; CNG allocates the
        // hash object, released before the algorithm in Drop.
        unsafe {
            BCryptOpenAlgorithmProvider(
                &mut value.algorithm,
                w!("SHA256"),
                PCWSTR::null(),
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
            .ok()?;
            BCryptCreateHash(value.algorithm, &mut value.hash, None, None, 0).ok()?;
        }
        Ok(value)
    }
    pub fn update(&mut self, bytes: &[u8]) -> StoreResult<()> {
        // SAFETY: valid hash handle; CNG reads the borrowed slice only.
        unsafe { BCryptHashData(self.hash, bytes, 0).ok()? };
        Ok(())
    }
    pub fn finish(self) -> StoreResult<String> {
        let mut bytes = [0; 32];
        // SAFETY: valid hash handle and a 32-byte output for SHA-256.
        unsafe { BCryptFinishHash(self.hash, &mut bytes, 0).ok()? };
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }
}
impl Drop for Sha256 {
    fn drop(&mut self) {
        // SAFETY: handles were created by this value and are released once.
        unsafe {
            if !self.hash.0.is_null() {
                let _ = BCryptDestroyHash(self.hash);
            }
            if !self.algorithm.0.is_null() {
                let _ = BCryptCloseAlgorithmProvider(self.algorithm, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_matches_known_vectors() {
        let mut d = super::Sha256::new().unwrap();
        d.update(b"ab").unwrap();
        d.update(b"c").unwrap();
        assert_eq!(
            d.finish().unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
