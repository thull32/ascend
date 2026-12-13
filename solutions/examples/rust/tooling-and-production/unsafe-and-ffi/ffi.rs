mod libc_wrap {
    use std::cmp::Ordering;
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr::NonNull;

    // The C library is linked into every Rust program on Linux already; these
    // declarations are copied from the C headers, and only we can check them.
    unsafe extern "C" {
        /// `char *strdup(const char *s);` returns memory from `malloc`.
        fn strdup(s: *const c_char) -> *mut c_char;
        /// `void free(void *p);`
        fn free(p: *mut c_void);
        /// `void qsort(void *base, size_t n, size_t size, int (*cmp)(const void *, const void *));`
        fn qsort(
            base: *mut c_void,
            n: usize,
            size: usize,
            cmp: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int,
        );
        /// `pid_t getpid(void);` cannot fail and takes nothing to get wrong,
        /// so callers need no `unsafe`.
        safe fn getpid() -> c_int;
    }

    /// A string C allocated, which C must free: owned here, freed on drop.
    pub struct CText(NonNull<c_char>);

    impl CText {
        /// A copy of `s` in C's heap, or `None` when `malloc` fails.
        pub fn dup(s: &CStr) -> Option<CText> {
            // SAFETY: `s` is NUL-terminated and outlives the call; `strdup`
            // only reads it.
            let p = unsafe { strdup(s.as_ptr()) };
            NonNull::new(p).map(CText)
        }

        pub fn as_c_str(&self) -> &CStr {
            // SAFETY: the pointer came from `strdup`, so it is NUL-terminated,
            // and it stays valid until `drop`, which needs `&mut self`: the
            // returned borrow of `self` cannot outlive it.
            unsafe { CStr::from_ptr(self.0.as_ptr()) }
        }
    }

    impl Drop for CText {
        fn drop(&mut self) {
            // SAFETY: allocated by `strdup` (so by `malloc`), owned only by
            // this value, and freed exactly once, here.
            unsafe { free(self.0.as_ptr().cast()) };
        }
    }

    // SAFETY: a `CText` is the only owner of its allocation, and `malloc`'s
    // memory may be freed from any thread.
    unsafe impl Send for CText {}

    unsafe extern "C" fn compare_i32(a: *const c_void, b: *const c_void) -> c_int {
        // SAFETY: `sort_with_qsort` hands `qsort` a slice of `i32`, and qsort
        // calls this with two pointers to its elements.
        let (a, b) = unsafe { (*a.cast::<i32>(), *b.cast::<i32>()) };
        match a.cmp(&b) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }

    /// Sorts with C's `qsort`. (Use `sort_unstable`: this is a demonstration.)
    pub fn sort_with_qsort(v: &mut [i32]) {
        // SAFETY: base, length and element size describe `v` exactly, and
        // `compare_i32` reads only `i32`s and cannot panic.
        unsafe {
            qsort(v.as_mut_ptr().cast(), v.len(), size_of::<i32>(), compare_i32);
        }
    }

    pub fn process_id() -> i32 {
        getpid()
    }
}

use std::ffi::CString;

fn main() {
    let name = CString::new("ascend").expect("a literal has no interior NUL");
    let copy = libc_wrap::CText::dup(&name).expect("malloc should not fail here");
    println!("{:?} has {} bytes", copy.as_c_str(), copy.as_c_str().count_bytes());

    println!("{:?}", CString::new("half\0way"));

    let mut v = [42, -7, 19, 0, -7];
    libc_wrap::sort_with_qsort(&mut v);
    println!("{v:?}");
    println!("{}", u32::try_from(libc_wrap::process_id()) == Ok(std::process::id()));
}
