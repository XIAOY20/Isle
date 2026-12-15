#![no_std]

// Only for this x86_64-pc-windows-msvc Rust EXE when the VS import/static
// libraries are missing. Windows initializes native TLS and invokes the
// callbacks in .CRT$XL* (including std TLS destructors). No C++ constructors
// or Rust proc-macro DLLs are supported by this fallback entry point.
core::arch::global_asm!(
    r#"
    .section .tls,"dw"
    .p2align 4
_start_tls:
    .byte 0
    .section .tls$ZZZ,"dw"
_end_tls:
    .byte 0

    .section .CRT$XLA,"dr"
    .p2align 3
_tls_callbacks:
    .quad 0
    .section .CRT$XLZ,"dr"
    .p2align 3
    .quad 0

    .data
    .p2align 2
    .globl _tls_index
_tls_index:
    .long 0
    .section .rdata,"dr"
    .p2align 3
    .globl _tls_used
_tls_used:
    .quad _start_tls, _end_tls, _tls_index, _tls_callbacks+8
    .long 0, 0

    .globl _fltused
_fltused:
    .long 0x9875

    // MSVC static type descriptor for Rust panic unwinding.
    .p2align 3
    .globl "??_7type_info@@6B@"
"??_7type_info@@6B@":
    .quad "??1type_info@@UEAA@XZ"
"#
);

extern "C" {
    fn main(argc: i32, argv: *const *const u8) -> i32;
}
extern "system" {
    fn ExitProcess(code: u32) -> !;
}

#[no_mangle]
pub unsafe extern "system" fn isle_start() -> ! {
    // Rust std on Windows reads the Unicode process arguments directly.
    let argv = [core::ptr::null()];
    let code = main(0, argv.as_ptr());
    ExitProcess(code as u32)
}
