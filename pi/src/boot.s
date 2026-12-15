// BeeCodersOs on the Raspberry Pi 3: entry from the firmware.
//
// The firmware starts every core at _start with x0 = address of the device
// tree (or 0), at EL2 (QEMU with an ELF file: EL3). Core 0 goes on: down to
// EL1, a stack, a zeroed .bss, then `kmain(dtb, first EL)`. The other cores
// wait here (the firmware's own stub usually keeps them already).

.section .text.boot, "ax"
.global _start
_start:
    mrs     x1, mpidr_el1
    and     x1, x1, #3
    cbnz    x1, park

    mov     x19, x0                 // device tree, for kmain
    mrs     x20, CurrentEL
    lsr     x20, x20, #2            // the level we were started at, for kmain

    cmp     x20, #3
    b.ne    check_el2
    // EL3 -> EL2: the lower levels are 64-bit and not secure.
    msr     cptr_el3, xzr           // no floating-point traps
    mov     x2, #0x5b1              // RW | HCE | SMD | RES1 | NS
    msr     scr_el3, x2
    mov     x2, #0x3c9              // EL2h, interrupts masked
    msr     spsr_el3, x2
    adr     x2, in_el2
    msr     elr_el3, x2
    eret

check_el2:
    cmp     x20, #2
    b.ne    in_el1
in_el2:
    // EL2 -> EL1: EL1 is 64-bit, may read the timers, no floating-point traps.
    mrs     x2, cnthctl_el2
    orr     x2, x2, #3
    msr     cnthctl_el2, x2
    msr     cntvoff_el2, xzr
    mov     x2, #0x33ff
    msr     cptr_el2, x2
    mov     x2, #(1 << 31)          // HCR_EL2.RW
    msr     hcr_el2, x2
    // SCTLR_EL1: the fixed-one bits, MMU and data cache off, instruction cache on.
    mov     x2, #0x1800
    movk    x2, #0x30d0, lsl #16
    msr     sctlr_el1, x2
    mov     x2, #0x3c5              // EL1h, interrupts masked
    msr     spsr_el2, x2
    adr     x2, in_el1
    msr     elr_el2, x2
    eret

in_el1:
    msr     SPSel, #1
    mov     x2, #(3 << 20)          // CPACR_EL1.FPEN: floating point and NEON allowed
    msr     cpacr_el1, x2
    adr     x2, vectors
    msr     vbar_el1, x2
    isb

    ldr     x2, =__stack_top
    mov     sp, x2

    ldr     x2, =__bss_start
    ldr     x3, =__bss_end
1:  cmp     x2, x3
    b.hs    2f
    str     xzr, [x2], #8
    b       1b
2:
    mov     x0, x19
    mov     x1, x20
    bl      kmain

park:
    wfe
    b       park

.ltorg

// Exception vectors. Every entry makes room for a frame (800 bytes: x0-x30,
// ELR, SPSR, FPCR, FPSR, q0-q31; `Frame` in irq.rs), saves x0 and x1 and
// goes on below. An interrupt from the kernel itself (entry 5) calls
// `irq_handler(frame)` and returns to what was running; everything else is
// a fault: `exception_report(entry, frame)` prints it and stops.
.macro vector n, target
.balign 0x80
    sub     sp, sp, #800
    stp     x0, x1, [sp]
    mov     x0, #\n
    b       \target
.endm

.balign 0x800
vectors:
    vector 0, fault_entry
    vector 1, fault_entry
    vector 2, fault_entry
    vector 3, fault_entry
    vector 4, fault_entry
    vector 5, irq_entry
    vector 6, fault_entry
    vector 7, fault_entry
    vector 8, fault_entry
    vector 9, fault_entry
    vector 10, fault_entry
    vector 11, fault_entry
    vector 12, fault_entry
    vector 13, fault_entry
    vector 14, fault_entry
    vector 15, fault_entry

.macro save_frame
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    mrs     x2, elr_el1
    mrs     x3, spsr_el1
    stp     x30, x2, [sp, #240]
    str     x3, [sp, #256]
    mrs     x2, fpcr
    mrs     x3, fpsr
    stp     x2, x3, [sp, #264]
    stp     q0, q1, [sp, #288]
    stp     q2, q3, [sp, #320]
    stp     q4, q5, [sp, #352]
    stp     q6, q7, [sp, #384]
    stp     q8, q9, [sp, #416]
    stp     q10, q11, [sp, #448]
    stp     q12, q13, [sp, #480]
    stp     q14, q15, [sp, #512]
    stp     q16, q17, [sp, #544]
    stp     q18, q19, [sp, #576]
    stp     q20, q21, [sp, #608]
    stp     q22, q23, [sp, #640]
    stp     q24, q25, [sp, #672]
    stp     q26, q27, [sp, #704]
    stp     q28, q29, [sp, #736]
    stp     q30, q31, [sp, #768]
.endm

irq_entry:
    save_frame
    mov     x0, sp
    bl      irq_handler
    ldp     q0, q1, [sp, #288]
    ldp     q2, q3, [sp, #320]
    ldp     q4, q5, [sp, #352]
    ldp     q6, q7, [sp, #384]
    ldp     q8, q9, [sp, #416]
    ldp     q10, q11, [sp, #448]
    ldp     q12, q13, [sp, #480]
    ldp     q14, q15, [sp, #512]
    ldp     q16, q17, [sp, #544]
    ldp     q18, q19, [sp, #576]
    ldp     q20, q21, [sp, #608]
    ldp     q22, q23, [sp, #640]
    ldp     q24, q25, [sp, #672]
    ldp     q26, q27, [sp, #704]
    ldp     q28, q29, [sp, #736]
    ldp     q30, q31, [sp, #768]
    ldp     x2, x3, [sp, #264]
    msr     fpcr, x2
    msr     fpsr, x3
    ldr     x3, [sp, #256]
    ldp     x30, x2, [sp, #240]
    msr     elr_el1, x2
    msr     spsr_el1, x3
    ldp     x28, x29, [sp, #224]
    ldp     x26, x27, [sp, #208]
    ldp     x24, x25, [sp, #192]
    ldp     x22, x23, [sp, #176]
    ldp     x20, x21, [sp, #160]
    ldp     x18, x19, [sp, #144]
    ldp     x16, x17, [sp, #128]
    ldp     x14, x15, [sp, #112]
    ldp     x12, x13, [sp, #96]
    ldp     x10, x11, [sp, #80]
    ldp     x8, x9, [sp, #64]
    ldp     x6, x7, [sp, #48]
    ldp     x4, x5, [sp, #32]
    ldp     x2, x3, [sp, #16]
    ldp     x0, x1, [sp, #0]
    add     sp, sp, #800
    eret

fault_entry:
    save_frame
    mov     x1, sp
    bl      exception_report
    b       park
