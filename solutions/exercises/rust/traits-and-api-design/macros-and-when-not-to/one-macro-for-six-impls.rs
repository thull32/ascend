/// A fixed-width integer in a binary protocol, big-endian on the wire.
pub trait Wire: Sized {
    /// How many bytes the value takes on the wire.
    const WIDTH: usize;

    /// Appends the value's bytes to `out`.
    fn put(&self, out: &mut Vec<u8>);

    /// Reads a value from the front of `bytes`, or `None` if there are too few.
    fn get(bytes: &[u8]) -> Option<Self>;
}

/// `to_be_bytes` and `from_be_bytes` are inherent methods of each integer
/// type, not methods of any trait, so a generic impl cannot call them. One
/// macro writes the six impls, and the width comes from the type itself.
macro_rules! impl_wire {
    ($($t:ty),+ $(,)?) => {
        $(
            impl Wire for $t {
                const WIDTH: usize = size_of::<$t>();

                fn put(&self, out: &mut Vec<u8>) {
                    out.extend_from_slice(&self.to_be_bytes());
                }

                fn get(bytes: &[u8]) -> Option<Self> {
                    let head = bytes.get(..Self::WIDTH)?;
                    Some(<$t>::from_be_bytes(head.try_into().ok()?))
                }
            }
        )+
    };
}

impl_wire!(u8, u16, u32, u64, i32, i64);

/// Encodes a header: a version byte, a 16-bit flags field and a 64-bit id.
pub fn header(version: u8, flags: u16, id: u64) -> Vec<u8> {
    let mut out = Vec::new();
    version.put(&mut out);
    flags.put(&mut out);
    id.put(&mut out);
    out
}
