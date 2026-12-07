use std::fmt;

/// Why a hook was not installed. The target is left as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// This hook already patched a function.
    AlreadyInstalled,
    /// The member already holds another original: the hook keeps one.
    OtherOriginal,
    /// The target is not committed, readable code.
    Unreadable,
    /// The instruction at `offset` could not be decoded.
    Undecodable { offset: usize },
    /// A return at `offset`, inside the bytes the patch would replace: the
    /// function is too short to patch.
    Return { offset: usize },
    /// An instruction at `offset` that cannot run anywhere else: an
    /// interrupt, an invalid opcode, or a transaction.
    Unmovable { offset: usize },
    /// The function ends after `len` bytes, before the patch does, and what
    /// follows it is not padding.
    TooShort { len: usize },
    /// No free memory within reach of the target for its stub.
    NoNearMemory,
    /// The moved instructions could not be encoded for the stub.
    Encode(String),
    /// A Windows call failed with `code`.
    Os { call: &'static str, code: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::AlreadyInstalled => f.write_str("the hook is already installed"),
            Error::OtherOriginal => f.write_str("the member already holds another original"),
            Error::Unreadable => f.write_str("the target is not readable code"),
            Error::Undecodable { offset } => write!(f, "undecodable instruction, offset={offset}"),
            Error::Return { offset } => write!(f, "a return inside the patch, offset={offset}"),
            Error::Unmovable { offset } => {
                write!(f, "an instruction that cannot move, offset={offset}")
            }
            Error::TooShort { len } => write!(f, "the function ends before the patch, len={len}"),
            Error::NoNearMemory => f.write_str("no free memory within 2 GB of the target"),
            Error::Encode(message) => write!(f, "the stub could not be encoded, {message}"),
            Error::Os { call, code } => write!(f, "{call} failed, error={code}"),
        }
    }
}

impl std::error::Error for Error {}
