use std::{fmt, io};

use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Token(Zeroizing<String>);

impl Token {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty() && text.len() <= 2048 && text.bytes().all(|b| b.is_ascii_graphic()))
            .then(|| Self(Zeroizing::new(text.to_owned())))
    }

    pub fn value(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

#[cfg(windows)]
pub use native::{forget, load, store};

#[cfg(windows)]
#[allow(unsafe_code)]
mod native {
    use super::*;
    use std::{ptr, slice};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    fn target() -> Vec<u16> {
        "Melondae/ImageChest/v1\0".encode_utf16().collect()
    }

    struct ReadCredential(*mut CREDENTIALW);

    impl Drop for ReadCredential {
        fn drop(&mut self) {
            // CredReadW allocated this buffer. Only CredFree releases it.
            unsafe { CredFree(self.0.cast()) };
        }
    }

    pub fn load() -> io::Result<Option<Token>> {
        load_at(&target())
    }

    fn load_at(target: &[u16]) -> io::Result<Option<Token>> {
        let mut found = ptr::null_mut();
        // Target is UTF-16 with a terminator and found is a writable out pointer.
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
            return missing().map(|()| None);
        }
        if found.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let credential = ReadCredential(found);
        // The result is live until credential drops. Reject empty or oversized blobs before reading.
        let record = unsafe { &*credential.0 };
        if record.CredentialBlob.is_null() || !(1..=2048).contains(&record.CredentialBlobSize) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = unsafe {
            slice::from_raw_parts(record.CredentialBlob, record.CredentialBlobSize as usize)
        };
        std::str::from_utf8(bytes)
            .ok()
            .and_then(Token::parse)
            .map(Some)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    pub fn store(token: &Token) -> io::Result<()> {
        store_at(&mut target(), token)
    }

    fn store_at(target: &mut [u16], token: &Token) -> io::Result<()> {
        let mut user = [0u16];
        let mut blob = Zeroizing::new(token.value().as_bytes().to_vec());
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_mut_ptr(),
            ..Default::default()
        };
        // All pointers in the record are valid for the duration of this synchronous call.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn forget() -> io::Result<()> {
        forget_at(&target())
    }

    fn forget_at(target: &[u16]) -> io::Result<()> {
        // Target is UTF-16 with a terminator. The request addresses only our generic credential.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            return missing();
        }
        Ok(())
    }

    fn missing() -> io::Result<()> {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(())
        } else {
            Err(error)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn credential_roundtrip_uses_a_separate_test_entry() {
            struct TestTarget(Vec<u16>);
            impl Drop for TestTarget {
                fn drop(&mut self) {
                    let _ = forget_at(&self.0);
                }
            }
            let mut target = TestTarget(
                format!("Melondae/QA/{}\0", std::process::id())
                    .encode_utf16()
                    .collect(),
            );
            let secret = Token::parse("synthetic-key-only").unwrap();
            assert!(load_at(&target.0).unwrap().is_none());
            store_at(&mut target.0, &secret).unwrap();
            assert!(
                load_at(&target.0)
                    .unwrap()
                    .is_some_and(|value| value.value() == secret.value())
            );
            forget_at(&target.0).unwrap();
            assert!(load_at(&target.0).unwrap().is_none());
        }
    }
}

#[cfg(not(windows))]
pub fn load() -> io::Result<Option<Token>> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn store(_: &Token) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(windows))]
pub fn forget() -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
