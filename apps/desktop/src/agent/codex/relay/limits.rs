// Both launchers and the host use the same fail-closed policy vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    Ordinary,
    Research,
}

impl Policy {
    #[allow(dead_code)]
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Ordinary => "1",
            Self::Research => "research",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn parse(value: &str) -> std::io::Result<Self> {
        match value {
            "1" => Ok(Self::Ordinary),
            "research" => Ok(Self::Research),
            _ => Err(std::io::Error::other("invalid relay policy")),
        }
    }
}
