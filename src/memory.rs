/// Makes the allocator hand large freed blocks back to the system at once.
/// `false` when it refused, which costs memory but nothing else.
///
/// Call it before starting any thread.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn return_freed_blocks() -> bool {
    use std::ffi::c_int;

    unsafe extern "C" {
        fn mallopt(parameter: c_int, value: c_int) -> c_int;
    }
    /// From `malloc.h`.
    const M_MMAP_THRESHOLD: c_int = -3;
    /// The initial value of glibc. Setting it stops glibc from raising it up to
    /// 32 MiB, which would leave decoded pictures in the heap of each thread.
    const THRESHOLD: c_int = 128 * 1024;

    // Not `MALLOC_MMAP_THRESHOLD_` in the image: it would not reach a build run
    // from source, and no test of the program would notice when it is lost.
    // SAFETY: the signature is that of glibc, and no other thread is running.
    unsafe { mallopt(M_MMAP_THRESHOLD, THRESHOLD) != 0 }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn return_freed_blocks() -> bool {
    true
}
