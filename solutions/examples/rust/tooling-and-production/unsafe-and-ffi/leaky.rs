mod stack {
    pub struct InlineStack<const N: usize> {
        items: [u32; N],
        pub len: usize, // public: any code can now break `len <= N`
    }

    impl<const N: usize> InlineStack<N> {
        pub fn new() -> Self {
            InlineStack { items: [0; N], len: 0 }
        }

        pub fn as_slice(&self) -> &[u32] {
            // SAFETY: len <= N ... but nothing guarantees it any more.
            unsafe { self.items.get_unchecked(..self.len) }
        }
    }
}

fn main() {
    let mut s = stack::InlineStack::<4>::new();
    s.len = 6; // safe code: no `unsafe` anywhere in this function
    println!("{:?}", s.as_slice());
}
