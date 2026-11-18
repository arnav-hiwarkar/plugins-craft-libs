use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use filebuffer::FileBuffer;
use sha2::{Digest, Sha256};

use crate::error::NnError;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelId([u8; 32]);

impl ModelId {
    pub fn of(bytes: &[u8]) -> ModelId {
        ModelId(Sha256::digest(bytes).into())
    }

    pub fn parse(hex: &str) -> Result<ModelId, NnError> {
        let digits = hex.as_bytes();
        if digits.len() != 64 {
            return Err(NnError::BadId);
        }
        let mut id = [0u8; 32];
        for (byte, pair) in id.iter_mut().zip(digits.chunks_exact(2)) {
            *byte = (nibble(pair[0])? << 4) | nibble(pair[1])?;
        }
        Ok(ModelId(id))
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn nibble(digit: u8) -> Result<u8, NnError> {
    match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        _ => Err(NnError::BadId),
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

impl fmt::Debug for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ModelId({})", self.hex())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreLimits {
    pub max_model_bytes: u64,
}

impl Default for StoreLimits {
    fn default() -> Self {
        StoreLimits { max_model_bytes: 4 << 30 }
    }
}

#[derive(Clone)]
pub struct ModelSegment {
    id: ModelId,
    buf: Arc<FileBuffer>,
}

impl ModelSegment {
    pub fn id(&self) -> ModelId {
        self.id
    }

    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

impl fmt::Debug for ModelSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelSegment").field("id", &self.id).field("len", &self.len()).finish()
    }
}

pub struct ModelStore {
    dir: PathBuf,
    limits: StoreLimits,
    mapped: Mutex<HashMap<ModelId, Weak<FileBuffer>>>,
}

fn hash_stream(source: &mut dyn Read, limit: u64, mut sink: impl FnMut(&[u8]) -> io::Result<()>) -> Result<ModelId, NnError> {
    let mut hasher = Sha256::new();
    let mut taken = source.take(limit.saturating_add(1));
    let mut buf = vec![0u8; 1 << 16];
    let mut len = 0u64;
    loop {
        let n = match taken.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(NnError::Io(e)),
        };
        len += n as u64;
        if len > limit {
            return Err(NnError::TooLarge { limit });
        }
        hasher.update(&buf[..n]);
        sink(&buf[..n])?;
    }
    if len == 0 {
        return Err(NnError::Empty);
    }
    Ok(ModelId(hasher.finalize().into()))
}

impl ModelStore {
    pub fn open(root: &Path, limits: StoreLimits) -> Result<Self, NnError> {
        let dir = root.join("sha256");
        fs::create_dir_all(&dir)?;
        Ok(ModelStore { dir, limits, mapped: Mutex::new(HashMap::new()) })
    }

    pub fn suite_root() -> Option<PathBuf> {
        let suite = if cfg!(any(target_os = "macos", windows)) { "ArtCraft" } else { "artcraft" };
        dirs::data_local_dir().map(|d| d.join(suite).join("models"))
    }

    pub fn path(&self, id: &ModelId) -> PathBuf {
        self.dir.join(id.hex())
    }

    pub fn contains(&self, id: &ModelId) -> bool {
        self.path(id).is_file()
    }

    pub fn install_from(&self, source: &mut dyn Read, expect: &ModelId) -> Result<ModelId, NnError> {
        if self.contains(expect) {
            return Ok(*expect);
        }
        let path = self.path(expect);
        let mut refused = None;
        let written = craft_atomic::write_new_with(&path, |file| {
            let outcome = hash_stream(source, self.limits.max_model_bytes, |chunk| file.write_all(chunk));
            match outcome {
                Ok(actual) if actual == *expect => Ok(()),
                Ok(actual) => {
                    refused = Some(NnError::HashMismatch { expected: *expect, actual });
                    Err(io::Error::other("model refused"))
                }
                Err(e) => {
                    refused = Some(e);
                    Err(io::Error::other("model refused"))
                }
            }
        });
        if let Some(e) = refused {
            return Err(e);
        }
        match written {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && self.verify(expect).is_ok() => return Ok(*expect),
            Err(e) => return Err(NnError::Io(e)),
        }
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms)?;
        Ok(*expect)
    }

    pub fn install_file(&self, path: &Path) -> Result<ModelId, NnError> {
        let id = hash_stream(&mut File::open(path)?, self.limits.max_model_bytes, |_| Ok(()))?;
        self.install_from(&mut File::open(path)?, &id)
    }

    pub fn map(&self, id: &ModelId) -> Result<ModelSegment, NnError> {
        let mut mapped = self.mapped.lock().unwrap_or_else(PoisonError::into_inner);
        mapped.retain(|_, weak| weak.strong_count() > 0);
        let buf = match mapped.get(id).and_then(Weak::upgrade) {
            Some(buf) => buf,
            None => {
                let path = self.path(id);
                if !path.is_file() {
                    return Err(NnError::NotFound(*id));
                }
                let buf = Arc::new(FileBuffer::open(&path)?);
                mapped.insert(*id, Arc::downgrade(&buf));
                buf
            }
        };
        drop(mapped);
        if buf.len() as u64 > self.limits.max_model_bytes {
            return Err(NnError::TooLarge { limit: self.limits.max_model_bytes });
        }
        let actual = ModelId::of(&buf);
        if actual != *id {
            return Err(NnError::HashMismatch { expected: *id, actual });
        }
        Ok(ModelSegment { id: *id, buf })
    }

    pub fn remove(&self, id: &ModelId) -> Result<(), NnError> {
        self.mapped.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        let path = self.path(id);
        if !path.is_file() {
            return Err(NnError::NotFound(*id));
        }
        #[cfg(windows)]
        {
            let mut perms = fs::metadata(&path)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(&path, perms)?;
        }
        fs::remove_file(&path)?;
        Ok(())
    }

    fn verify(&self, id: &ModelId) -> Result<(), NnError> {
        let actual = hash_stream(&mut File::open(self.path(id))?, self.limits.max_model_bytes, |_| Ok(()))?;
        if actual != *id {
            return Err(NnError::HashMismatch { expected: *id, actual });
        }
        Ok(())
    }
}
