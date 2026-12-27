//! The C structs whose layout later minor releases may extend: the
//! ones a host fills and the engine reads, `zmark_host_vtable` and
//! `zmark_highlighter` (decision 0069), and the reports the engine
//! fills and a host reads, `zmark_eager_edit_report` and
//! `zmark_lazy_invalidation`.
//!
//! Each starts with `struct_size`, which the host sets to
//! `sizeof(struct)` as its header declares it. A minor release appends
//! fields at the end and never moves or retypes one, so a struct from
//! an older header is a prefix of the current one.
//!
//! For a struct the host fills, the engine copies the bytes the host
//! declared into a zeroed struct, so a field the host's header did not
//! have reads as zero: a null hook, which declines, or an empty span.
//! A host built against a newer header than the library may pass a
//! larger struct; the library accepts it when every byte past its own
//! struct is zero, and refuses it when the host set a field this
//! library does not know, since silently ignoring a hook would change
//! what the host asked for.
//!
//! For a report the engine fills, the engine writes only the bytes the
//! host declared, so a host built against an older header gets the
//! fields it knows and nothing past its struct. A host built against a
//! newer header gets every field this library has, and the bytes past
//! them stay as the host left them; the engine sets `struct_size` to
//! the bytes it wrote, so the host can tell which fields it filled.
//!
//! Appended fields are pointer-sized (function pointers, data
//! pointers, `size_t`), and no struct has padding after its last
//! field, so a field a release appends starts at the previous
//! release's `sizeof`, a `struct_size` names one release's struct and
//! no other, and the zero check reads only bytes the host wrote.

use std::mem::{MaybeUninit, size_of};

/// A `#[repr(C)]` struct whose first field is `struct_size: usize`.
///
/// # Safety
/// The implementing type must be `#[repr(C)]`, start with a `usize`
/// field holding its size, and be valid when every byte is zero: every
/// field a raw pointer, an optional function pointer, an integer, or a
/// struct of those.
// Only the C entry points read a host's struct back, so without them
// the sizes go unread.
#[cfg_attr(not(feature = "c-abi"), allow(dead_code))]
pub(crate) unsafe trait SizedStruct: Sized {
    /// The struct's name in the C header, for error messages.
    const C_NAME: &'static str;
    /// The struct's size in 1.0, the smallest `struct_size` accepted:
    /// the end of its last 1.0 field. Fields a later release appends
    /// leave it unchanged.
    const MIN_SIZE: usize;
}

/// A struct with every byte zero except `struct_size`, which holds the
/// struct's full size.
pub(crate) fn zeroed_sized<T: SizedStruct>() -> T {
    let mut value = MaybeUninit::<T>::zeroed();
    // SAFETY: `SizedStruct`'s contract: the first field is a `usize`
    // at offset zero, and every byte zero is a valid `T`.
    unsafe {
        value.as_mut_ptr().cast::<usize>().write(size_of::<T>());
        value.assume_init()
    }
}

/// Copies a host's struct whose first field declares its size.
///
/// # Errors
/// A message when `struct_size` is smaller than the 1.0 struct, or
/// when the host's struct is larger than this library's and sets a
/// byte past it.
///
/// # Safety
/// `ptr` must be non-null and valid for reads of a `usize`, and then
/// of the `struct_size` bytes it declares; those bytes must be a `T`
/// as the host's header lays it out, a prefix of this library's `T`
/// up to the smaller of the two sizes.
#[cfg(feature = "c-abi")]
pub(crate) unsafe fn read_sized<T: SizedStruct>(ptr: *const T) -> Result<T, String> {
    // SAFETY: the caller's contract: the first field is readable.
    let declared = unsafe { ptr.cast::<usize>().read_unaligned() };
    let full = size_of::<T>();
    if declared < T::MIN_SIZE {
        return Err(format!(
            "{name}.struct_size is {declared}, smaller than any {name} \
             (at least {min} bytes); set it to sizeof({name})",
            name = T::C_NAME,
            min = T::MIN_SIZE,
        ));
    }
    if declared > isize::MAX as usize {
        return Err(format!(
            "{name}.struct_size is {declared}, exceeding the maximum addressable object size",
            name = T::C_NAME,
        ));
    }
    if declared > full {
        // SAFETY: the caller's contract: `declared` bytes are readable.
        let extra =
            unsafe { std::slice::from_raw_parts(ptr.cast::<u8>().add(full), declared - full) };
        if extra.iter().any(|&byte| byte != 0) {
            return Err(format!(
                "{name} sets fields this library does not know: the host's \
                 struct is {declared} bytes and this library's is {full}; \
                 link a newer zmark",
                name = T::C_NAME,
            ));
        }
    }
    let mut value = MaybeUninit::<T>::zeroed();
    // SAFETY: the caller's contract makes `declared` bytes readable and
    // a valid prefix of `T`; the rest stays zero, which `SizedStruct`
    // makes valid. The regions cannot overlap: `value` is local.
    unsafe {
        std::ptr::copy_nonoverlapping(
            ptr.cast::<u8>(),
            value.as_mut_ptr().cast::<u8>(),
            declared.min(full),
        );
        value.as_mut_ptr().cast::<usize>().write(full);
        Ok(value.assume_init())
    }
}

/// Checks the size a host declared for a report the engine fills, and
/// returns how many bytes of it the engine writes: the declared size,
/// or this library's struct when the host's is larger.
///
/// # Errors
/// A message when `struct_size` is smaller than the 1.0 struct.
///
/// # Safety
/// `ptr` must be non-null and valid for reads of a `usize`.
#[cfg(feature = "c-abi")]
#[cfg_attr(not(feature = "incremental"), allow(dead_code))]
pub(crate) unsafe fn out_size<T: SizedStruct>(ptr: *const T) -> Result<usize, String> {
    // SAFETY: the caller's contract: the first field is readable.
    let declared = unsafe { ptr.cast::<usize>().read_unaligned() };
    if declared < T::MIN_SIZE {
        return Err(format!(
            "{name}.struct_size is {declared}, smaller than any {name} \
             (at least {min} bytes); set it to sizeof({name}) before the call",
            name = T::C_NAME,
            min = T::MIN_SIZE,
        ));
    }
    Ok(declared.min(size_of::<T>()))
}

/// Writes the first `len` bytes of `value` into a host's report and
/// sets its `struct_size` to `len`.
///
/// # Safety
/// `ptr` must be non-null and valid for writes of `len` bytes, and
/// `len` must come from [`out_size`] for the same pointer, so it is at
/// least the 1.0 struct and at most this library's.
#[cfg(feature = "c-abi")]
#[cfg_attr(not(feature = "incremental"), allow(dead_code))]
pub(crate) unsafe fn write_sized<T: SizedStruct>(ptr: *mut T, value: &T, len: usize) {
    debug_assert!((T::MIN_SIZE..=size_of::<T>()).contains(&len));
    // SAFETY: the caller's contract makes `len` bytes writable; `value`
    // is a whole `T`, so its first `len` bytes are readable, and it is
    // a reference, so it cannot overlap the host's struct, which only
    // the host's pointer reaches. The size field is the first
    // `usize`, inside the `len` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(value).cast::<u8>(),
            ptr.cast::<u8>(),
            len,
        );
        ptr.cast::<usize>().write_unaligned(len);
    }
}

#[cfg(all(test, feature = "c-abi"))]
mod tests {
    use super::{SizedStruct, out_size, read_sized, write_sized, zeroed_sized};
    use std::mem::{offset_of, size_of};

    /// A 1.0 struct of two fields and a later release's appended hook.
    #[repr(C)]
    #[derive(Debug)]
    struct Table {
        struct_size: usize,
        first: usize,
        added: Option<extern "C" fn() -> i32>,
    }

    // SAFETY: `#[repr(C)]`, a leading `usize`, and every field valid
    // when zero.
    unsafe impl SizedStruct for Table {
        const C_NAME: &'static str = "table";
        const MIN_SIZE: usize = offset_of!(Table, first) + size_of::<usize>();
    }

    extern "C" fn answer() -> i32 {
        42
    }

    #[test]
    fn a_whole_struct_copies_as_is() {
        let table = Table {
            struct_size: size_of::<Table>(),
            first: 7,
            added: Some(answer),
        };
        let read = unsafe { read_sized(&raw const table) }.expect("whole");
        assert_eq!(read.struct_size, size_of::<Table>());
        assert_eq!(read.first, 7);
        assert_eq!(read.added.map(|hook| hook()), Some(42));
    }

    #[test]
    fn an_older_struct_reads_its_missing_fields_as_zero() {
        // An older header's struct: the appended field is not there,
        // and its bytes in the host's memory are garbage.
        let older = [Table::MIN_SIZE, 7, usize::MAX];
        let read = unsafe { read_sized(older.as_ptr().cast::<Table>()) }.expect("older");
        assert_eq!(read.first, 7);
        assert!(read.added.is_none());
        assert_eq!(read.struct_size, size_of::<Table>());
    }

    #[test]
    fn a_size_below_one_point_zero_is_refused() {
        let short = [Table::MIN_SIZE - 1, 7, 0];
        let error = unsafe { read_sized(short.as_ptr().cast::<Table>()) }.unwrap_err();
        assert!(error.contains("set it to sizeof(table)"), "{error}");
        // A struct from before the size field: its first field is a
        // pointer, read as a size.
        let before = [0usize, 7, 0];
        assert!(unsafe { read_sized(before.as_ptr().cast::<Table>()) }.is_err());
    }

    #[test]
    fn a_newer_struct_with_zero_extra_bytes_is_accepted() {
        let newer = [size_of::<Table>() + size_of::<usize>(), 7, 0, 0];
        let read = unsafe { read_sized(newer.as_ptr().cast::<Table>()) }.expect("newer");
        assert_eq!(read.first, 7);
        assert_eq!(read.struct_size, size_of::<Table>());
    }

    #[test]
    fn a_newer_struct_that_sets_an_unknown_field_is_refused() {
        let newer = [size_of::<Table>() + size_of::<usize>(), 7, 0, 1];
        let error = unsafe { read_sized(newer.as_ptr().cast::<Table>()) }.unwrap_err();
        assert!(error.contains("link a newer zmark"), "{error}");
    }

    /// The report this library writes in the tests below.
    fn report() -> Table {
        Table {
            struct_size: size_of::<Table>(),
            first: 7,
            added: Some(answer),
        }
    }

    #[test]
    fn a_whole_report_is_written_whole() {
        let mut host = [size_of::<Table>(), 0, 0];
        let out = host.as_mut_ptr().cast::<Table>();
        let len = unsafe { out_size(out) }.expect("whole");
        assert_eq!(len, size_of::<Table>());
        unsafe { write_sized(out, &report(), len) };
        let written = unsafe { &*out };
        assert_eq!(written.struct_size, size_of::<Table>());
        assert_eq!(written.first, 7);
        assert_eq!(written.added.map(|hook| hook()), Some(42));
    }

    #[test]
    fn an_older_report_gets_only_the_fields_it_declared() {
        // An older header's report has no room for the appended field:
        // what follows it in the host's memory must stay as it was.
        let mut host = [Table::MIN_SIZE, 0, usize::MAX];
        let out = host.as_mut_ptr().cast::<Table>();
        let len = unsafe { out_size(out) }.expect("older");
        assert_eq!(len, Table::MIN_SIZE);
        unsafe { write_sized(out, &report(), len) };
        assert_eq!(host, [Table::MIN_SIZE, 7, usize::MAX]);
    }

    #[test]
    fn a_newer_report_gets_this_librarys_fields_and_their_size() {
        // A newer header's report: the field this library does not have
        // stays as the host left it, and the size says where the
        // library's fields end.
        let mut host = [size_of::<Table>() + size_of::<usize>(), 0, 0, 5];
        let out = host.as_mut_ptr().cast::<Table>();
        let len = unsafe { out_size(out) }.expect("newer");
        assert_eq!(len, size_of::<Table>());
        unsafe { write_sized(out, &report(), len) };
        assert_eq!(host[0], size_of::<Table>());
        assert_eq!(host[1], 7);
        assert_eq!(host[3], 5);
    }

    #[test]
    fn a_report_size_below_one_point_zero_is_refused() {
        let short = [Table::MIN_SIZE - 1, 0, 0];
        let error = unsafe { out_size(short.as_ptr().cast::<Table>()) }.unwrap_err();
        assert!(
            error.contains("set it to sizeof(table) before the call"),
            "{error}"
        );
        let unset = [0usize, 0, 0];
        assert!(unsafe { out_size(unset.as_ptr().cast::<Table>()) }.is_err());
    }

    #[test]
    fn zeroed_sets_only_the_size() {
        let table: Table = zeroed_sized();
        assert_eq!(table.struct_size, size_of::<Table>());
        assert_eq!(table.first, 0);
        assert!(table.added.is_none());
    }
}
