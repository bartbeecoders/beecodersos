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

// Exception vectors. Nothing is expected yet (interrupts stay masked), so
// every entry reports and stops: `exception_report(entry, esr, elr, far)`.
.macro vector n
.balign 0x80
    mov     x0, #\n
    mrs     x1, esr_el1
    mrs     x2, elr_el1
    mrs     x3, far_el1
    b       exception_report
.endm

.balign 0x800
vectors:
    vector 0
    vector 1
    vector 2
    vector 3
    vector 4
    vector 5
    vector 6
    vector 7
    vector 8
    vector 9
    vector 10
    vector 11
    vector 12
    vector 13
    vector 14
    vector 15
