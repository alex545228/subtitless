#[allow(dead_code)]
use bcrypt::{hash, verify, BcryptError, DEFAULT_COST};

#[allow(dead_code)]
pub fn hash_password(password: &str) -> Result<String, BcryptError> {
    hash(password, DEFAULT_COST)
}

#[allow(dead_code)]
pub fn verify_password(password: &str, hash: &str) -> Result<bool, BcryptError> {
    verify(password, hash)
}
