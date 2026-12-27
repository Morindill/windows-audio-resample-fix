//! The system file patches.

pub mod audiodg;
pub mod dsound;
pub mod xaudio;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum State {
    Original,
    Patched,
    /// The file does not contain the expected bytes exactly once.
    #[default]
    Unsupported,
}

pub fn find(data: &[u8], pattern: &[u8]) -> Vec<usize> {
    data.windows(pattern.len())
        .enumerate()
        .filter(|(_, window)| *window == pattern)
        .map(|(i, _)| i)
        .collect()
}
