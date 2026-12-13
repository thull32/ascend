use std::ffi::{c_int, c_void};
use std::panic;

unsafe extern "C" {
    fn qsort(
        base: *mut c_void,
        n: usize,
        size: usize,
        cmp: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int,
    );
}

unsafe extern "C" fn compare_ids(a: *const c_void, b: *const c_void) -> c_int {
    // SAFETY: `main` sorts a `[u32; 3]`, so both pointers are to its elements.
    let (a, b) = unsafe { (*a.cast::<u32>(), *b.cast::<u32>()) };
    assert!(a != 0 && b != 0, "0 is not a valid id"); // a panic inside a C callback
    a.cmp(&b) as c_int
}

fn main() {
    let mut ids: [u32; 3] = [3, 0, 2];
    let result = panic::catch_unwind(move || {
        // SAFETY: base, length and element size describe `ids` exactly.
        unsafe { qsort(ids.as_mut_ptr().cast(), ids.len(), size_of::<u32>(), compare_ids) };
        ids
    });
    println!("caught: {}", result.is_err());
}
