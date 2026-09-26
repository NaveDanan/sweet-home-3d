use crate::{ContentError, ContentRef};
use base64::Engine;
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;

/// The 20 raw bytes produced by SHA-1, the algorithm used by Sweet Home 3D.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha1Digest([u8; 20]);

impl Sha1Digest {
    pub const LENGTH: usize = 20;

    pub fn from_bytes(bytes: [u8; Self::LENGTH]) -> Self {
        Self(bytes)
    }

    pub fn try_from_slice(bytes: &[u8]) -> Option<Self> {
        let bytes: [u8; Self::LENGTH] = bytes.try_into().ok()?;
        Some(Self(bytes))
    }

    pub fn of_reader(mut reader: impl Read) -> Result<Self, std::io::Error> {
        let mut hasher = Sha1::new();
        let mut buffer = [0_u8; 8192];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(Self(hasher.finalize().into()))
    }

    pub fn as_bytes(&self) -> &[u8; Self::LENGTH] {
        &self.0
    }

    pub fn to_base64(self) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.0)
    }

    pub fn to_hex(self) -> String {
        let mut output = String::with_capacity(Self::LENGTH * 2);
        for byte in self.0 {
            use std::fmt::Write as _;
            write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
        }
        output
    }
}

impl fmt::Debug for Sha1Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Sha1Digest")
            .field(&self.to_hex())
            .finish()
    }
}

impl fmt::Display for Sha1Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

/// Java `ContentDigestManager.equals`: invalid content is never equal, while
/// valid content is equal solely by its computed SHA-1.
pub fn content_equal(left: &ContentRef, right: &ContentRef) -> bool {
    match (left.sha1(), right.sha1()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeduplicatedContent {
    pub digest: Sha1Digest,
    pub canonical: ContentRef,
    pub duplicates: Vec<ContentRef>,
}

/// Groups byte-equivalent content, retaining the first source as canonical and
/// preserving first-seen order for both groups and duplicates.
pub fn deduplicate(
    contents: impl IntoIterator<Item = ContentRef>,
) -> Result<Vec<DeduplicatedContent>, ContentError> {
    let mut groups = Vec::<DeduplicatedContent>::new();
    let mut digest_indices = BTreeMap::<Sha1Digest, usize>::new();
    for content in contents {
        let digest = content.sha1()?;
        if let Some(index) = digest_indices.get(&digest).copied() {
            groups[index].duplicates.push(content);
        } else {
            digest_indices.insert(digest, groups.len());
            groups.push(DeduplicatedContent {
                digest,
                canonical: content,
                duplicates: Vec::new(),
            });
        }
    }
    Ok(groups)
}
