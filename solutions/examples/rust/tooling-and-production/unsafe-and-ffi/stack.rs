mod stack {
    /// At most `N` values, stored inline: no heap allocation.
    pub struct InlineStack<T: Copy + Default, const N: usize> {
        items: [T; N],
        // Invariant: len <= N. Every unsafe block below relies on it, and only
        // code in this module can write the field.
        len: usize,
    }

    impl<T: Copy + Default, const N: usize> InlineStack<T, N> {
        pub fn new() -> Self {
            InlineStack { items: [T::default(); N], len: 0 }
        }

        /// Pushes `value`, or hands it back when the stack is full.
        pub fn push(&mut self, value: T) -> Result<(), T> {
            if self.len == N {
                return Err(value);
            }
            // SAFETY: len < N, checked just above, so the slot is in bounds.
            unsafe { *self.items.get_unchecked_mut(self.len) = value };
            self.len += 1;
            Ok(())
        }

        pub fn as_slice(&self) -> &[T] {
            // SAFETY: len <= N is the type's invariant: `new` starts it at 0,
            // `push` raises it only below N, and no other code can write it.
            unsafe { self.items.get_unchecked(..self.len) }
        }
    }
}

use stack::InlineStack;

fn main() {
    let mut s: InlineStack<u32, 4> = InlineStack::new();
    for v in [10, 20, 30, 40, 50] {
        if let Err(v) = s.push(v) {
            println!("full, {v} handed back");
        }
    }
    println!("{:?}", s.as_slice());
}
