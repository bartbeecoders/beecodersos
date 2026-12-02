/*
 * The arithmetic of the language model, on many numbers at once.
 *
 * The kernel is built without hardware floating point (the compiler emits
 * integer code only, so interrupts and thread switches need not save the
 * SSE/AVX registers). A language model is nothing but floating-point
 * arithmetic, hundreds of millions of multiplications per word, so these few
 * loops are written by hand. They are the only code that touches the
 * xmm/ymm registers, and they keep nothing in them between calls.
 *
 * Calling convention: System V (rdi, rsi, rdx, rcx, r8, r9), numbers are
 * always passed through pointers (a soft-float caller has no xmm0 to pass
 * them in). Vector lengths are multiples of 4 (`_sse2`) or 8 (`_avx2`); the
 * caller guarantees it. Nothing here needs aligned data.
 *
 * `_sse2`: every 64-bit processor.  `_avx2`: needs AVX2 and FMA, and an OS
 * that switched AVX on (see `Level` in kernels.rs).
 */

.section .rodata
.balign 16
bee_llm_one:     .float 1.0, 1.0, 1.0, 1.0
bee_llm_exp_hi:  .float 88.0, 88.0, 88.0, 88.0
bee_llm_exp_lo:  .float -87.33654, -87.33654, -87.33654, -87.33654
bee_llm_log2e:   .float 1.44269504088896341, 1.44269504088896341, 1.44269504088896341, 1.44269504088896341
bee_llm_ln2_hi:  .float 0.693359375, 0.693359375, 0.693359375, 0.693359375
bee_llm_ln2_lo:  .float -2.12194440e-4, -2.12194440e-4, -2.12194440e-4, -2.12194440e-4
bee_llm_exp_p0:  .float 1.9875691500e-4, 1.9875691500e-4, 1.9875691500e-4, 1.9875691500e-4
bee_llm_exp_p1:  .float 1.3981999507e-3, 1.3981999507e-3, 1.3981999507e-3, 1.3981999507e-3
bee_llm_exp_p2:  .float 8.3334519073e-3, 8.3334519073e-3, 8.3334519073e-3, 8.3334519073e-3
bee_llm_exp_p3:  .float 4.1665795894e-2, 4.1665795894e-2, 4.1665795894e-2, 4.1665795894e-2
bee_llm_exp_p4:  .float 1.6666665459e-1, 1.6666665459e-1, 1.6666665459e-1, 1.6666665459e-1
bee_llm_exp_p5:  .float 5.0000001201e-1, 5.0000001201e-1, 5.0000001201e-1, 5.0000001201e-1
bee_llm_i127:    .long 127, 127, 127, 127

.text

/* xmm0 = e^xmm0, four numbers at once (the Cephes method: e^x = 2^n * e^r
 * with r small, e^r by a polynomial). Uses xmm1-xmm4. */
.macro BEE_EXP
    minps xmm0, xmmword ptr [rip + bee_llm_exp_hi]
    maxps xmm0, xmmword ptr [rip + bee_llm_exp_lo]
    movaps xmm1, xmm0
    mulps xmm1, xmmword ptr [rip + bee_llm_log2e]
    cvtps2dq xmm2, xmm1                 /* n, rounded to nearest */
    cvtdq2ps xmm1, xmm2
    movaps xmm3, xmm1
    mulps xmm3, xmmword ptr [rip + bee_llm_ln2_hi]
    subps xmm0, xmm3
    mulps xmm1, xmmword ptr [rip + bee_llm_ln2_lo]
    subps xmm0, xmm1                    /* r = x - n ln 2 */
    movaps xmm3, xmm0
    mulps xmm3, xmm3                    /* r^2 */
    movaps xmm4, xmmword ptr [rip + bee_llm_exp_p0]
    mulps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_exp_p1]
    mulps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_exp_p2]
    mulps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_exp_p3]
    mulps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_exp_p4]
    mulps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_exp_p5]
    mulps xmm4, xmm3
    addps xmm4, xmm0
    addps xmm4, xmmword ptr [rip + bee_llm_one]
    paddd xmm2, xmmword ptr [rip + bee_llm_i127]
    pslld xmm2, 23                      /* 2^n as a float */
    mulps xmm4, xmm2
    movaps xmm0, xmm4
.endm

/* xmm0[0] = the sum of the four numbers in xmm0. Uses xmm1. */
.macro BEE_HSUM
    movaps xmm1, xmm0
    movhlps xmm1, xmm0
    addps xmm0, xmm1
    movaps xmm1, xmm0
    shufps xmm1, xmm1, 0x55
    addss xmm0, xmm1
.endm

/* Four 8-bit weights at [rsi + 2 + off] times four numbers at [r10 + 4*off],
 * added to xmm1. Uses xmm2, xmm3. */
.macro BEE_Q8_GROUP off
    movd xmm2, dword ptr [rsi + 2 + \off]
    punpcklbw xmm2, xmm2
    punpcklwd xmm2, xmm2
    psrad xmm2, 24                      /* sign-extended to 32 bits */
    cvtdq2ps xmm2, xmm2
    movups xmm3, xmmword ptr [r10 + 4 * \off]
    mulps xmm2, xmm3
    addps xmm1, xmm2
.endm

/*
 * y[r] = sum over the blocks b of row r: scale[r][b] * sum_j w[r][b][j] * x[b][j]
 *
 * The weights are in GGUF's Q8_0 layout, used as it lies in the file: blocks
 * of 34 bytes, a 16-bit scale (not read here: `scales` has them as floats)
 * followed by 32 signed bytes.
 *
 * bee_llm_matvec_q8_*(y: rdi, w: rsi, scales: rdx, x: rcx, rows: r8, blocks_per_row: r9)
 */
.global bee_llm_matvec_q8_sse2
bee_llm_matvec_q8_sse2:
    test r8, r8
    jz .Lq8s_done
.Lq8s_row:
    xorps xmm0, xmm0
    mov r10, rcx
    mov r11, r9
.Lq8s_block:
    xorps xmm1, xmm1
    BEE_Q8_GROUP 0
    BEE_Q8_GROUP 4
    BEE_Q8_GROUP 8
    BEE_Q8_GROUP 12
    BEE_Q8_GROUP 16
    BEE_Q8_GROUP 20
    BEE_Q8_GROUP 24
    BEE_Q8_GROUP 28
    movss xmm2, dword ptr [rdx]
    shufps xmm2, xmm2, 0
    mulps xmm1, xmm2
    addps xmm0, xmm1
    add rsi, 34
    add r10, 128
    add rdx, 4
    dec r11
    jnz .Lq8s_block
    BEE_HSUM
    movss dword ptr [rdi], xmm0
    add rdi, 4
    dec r8
    jnz .Lq8s_row
.Lq8s_done:
    ret

.global bee_llm_matvec_q8_avx2
bee_llm_matvec_q8_avx2:
    test r8, r8
    jz .Lq8a_done
.Lq8a_row:
    vxorps xmm0, xmm0, xmm0
    mov r10, rcx
    mov r11, r9
.Lq8a_block:
    vpmovsxbd ymm1, qword ptr [rsi + 2]
    vpmovsxbd ymm2, qword ptr [rsi + 10]
    vpmovsxbd ymm3, qword ptr [rsi + 18]
    vpmovsxbd ymm4, qword ptr [rsi + 26]
    vcvtdq2ps ymm1, ymm1
    vcvtdq2ps ymm2, ymm2
    vcvtdq2ps ymm3, ymm3
    vcvtdq2ps ymm4, ymm4
    vmulps ymm1, ymm1, ymmword ptr [r10]
    vmulps ymm3, ymm3, ymmword ptr [r10 + 64]
    vfmadd231ps ymm1, ymm2, ymmword ptr [r10 + 32]
    vfmadd231ps ymm3, ymm4, ymmword ptr [r10 + 96]
    vbroadcastss ymm5, dword ptr [rdx]
    vaddps ymm1, ymm1, ymm3
    vfmadd231ps ymm0, ymm1, ymm5
    add rsi, 34
    add r10, 128
    add rdx, 4
    dec r11
    jnz .Lq8a_block
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vmovhlps xmm1, xmm0, xmm0
    vaddps xmm0, xmm0, xmm1
    vshufps xmm1, xmm0, xmm0, 0x55
    vaddss xmm0, xmm0, xmm1
    vmovss dword ptr [rdi], xmm0
    add rdi, 4
    dec r8
    jnz .Lq8a_row
.Lq8a_done:
    vzeroupper
    ret

/*
 * y[r] = sum_j w[r][j] * x[j]     (n a multiple of 8)
 * bee_llm_matvec_f32_*(y: rdi, w: rsi, x: rdx, rows: rcx, n: r8)
 */
.global bee_llm_matvec_f32_sse2
bee_llm_matvec_f32_sse2:
    test rcx, rcx
    jz .Lmfs_done
.Lmfs_row:
    xorps xmm0, xmm0
    xorps xmm4, xmm4
    xor eax, eax
.Lmfs_in:
    movups xmm1, xmmword ptr [rsi + rax * 4]
    movups xmm2, xmmword ptr [rdx + rax * 4]
    mulps xmm1, xmm2
    addps xmm0, xmm1
    movups xmm1, xmmword ptr [rsi + rax * 4 + 16]
    movups xmm2, xmmword ptr [rdx + rax * 4 + 16]
    mulps xmm1, xmm2
    addps xmm4, xmm1
    add rax, 8
    cmp rax, r8
    jb .Lmfs_in
    addps xmm0, xmm4
    BEE_HSUM
    movss dword ptr [rdi], xmm0
    add rdi, 4
    lea rsi, [rsi + r8 * 4]
    dec rcx
    jnz .Lmfs_row
.Lmfs_done:
    ret

.global bee_llm_matvec_f32_avx2
bee_llm_matvec_f32_avx2:
    test rcx, rcx
    jz .Lmfa_done
.Lmfa_row:
    vxorps xmm0, xmm0, xmm0
    xor eax, eax
.Lmfa_in:
    vmovups ymm1, ymmword ptr [rsi + rax * 4]
    vfmadd231ps ymm0, ymm1, ymmword ptr [rdx + rax * 4]
    add rax, 8
    cmp rax, r8
    jb .Lmfa_in
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vmovhlps xmm1, xmm0, xmm0
    vaddps xmm0, xmm0, xmm1
    vshufps xmm1, xmm0, xmm0, 0x55
    vaddss xmm0, xmm0, xmm1
    vmovss dword ptr [rdi], xmm0
    add rdi, 4
    lea rsi, [rsi + r8 * 4]
    dec rcx
    jnz .Lmfa_row
.Lmfa_done:
    vzeroupper
    ret

/*
 * y[j] = sum_r p[r] * w[r][j]     (n a multiple of 8; rows may be 0)
 * bee_llm_tmatvec_f32_*(y: rdi, w: rsi, p: rdx, rows: rcx, n: r8)
 */
.global bee_llm_tmatvec_f32_sse2
bee_llm_tmatvec_f32_sse2:
    xorps xmm0, xmm0
    xor eax, eax
.Ltms_zero:
    movups xmmword ptr [rdi + rax * 4], xmm0
    movups xmmword ptr [rdi + rax * 4 + 16], xmm0
    add rax, 8
    cmp rax, r8
    jb .Ltms_zero
    test rcx, rcx
    jz .Ltms_done
.Ltms_row:
    movss xmm1, dword ptr [rdx]
    shufps xmm1, xmm1, 0
    xor eax, eax
.Ltms_in:
    movups xmm2, xmmword ptr [rsi + rax * 4]
    mulps xmm2, xmm1
    movups xmm3, xmmword ptr [rdi + rax * 4]
    addps xmm3, xmm2
    movups xmmword ptr [rdi + rax * 4], xmm3
    movups xmm2, xmmword ptr [rsi + rax * 4 + 16]
    mulps xmm2, xmm1
    movups xmm3, xmmword ptr [rdi + rax * 4 + 16]
    addps xmm3, xmm2
    movups xmmword ptr [rdi + rax * 4 + 16], xmm3
    add rax, 8
    cmp rax, r8
    jb .Ltms_in
    lea rsi, [rsi + r8 * 4]
    add rdx, 4
    dec rcx
    jnz .Ltms_row
.Ltms_done:
    ret

.global bee_llm_tmatvec_f32_avx2
bee_llm_tmatvec_f32_avx2:
    vxorps xmm0, xmm0, xmm0
    xor eax, eax
.Ltma_zero:
    vmovups ymmword ptr [rdi + rax * 4], ymm0
    add rax, 8
    cmp rax, r8
    jb .Ltma_zero
    test rcx, rcx
    jz .Ltma_done
.Ltma_row:
    vbroadcastss ymm1, dword ptr [rdx]
    xor eax, eax
.Ltma_in:
    vmovups ymm2, ymmword ptr [rdi + rax * 4]
    vfmadd231ps ymm2, ymm1, ymmword ptr [rsi + rax * 4]
    vmovups ymmword ptr [rdi + rax * 4], ymm2
    add rax, 8
    cmp rax, r8
    jb .Ltma_in
    lea rsi, [rsi + r8 * 4]
    add rdx, 4
    dec rcx
    jnz .Ltma_row
.Ltma_done:
    vzeroupper
    ret

/*
 * In place: x[i] = e^((x[i] - max) * scale) / sum of those   (n > 0, a multiple of 4)
 * bee_llm_softmax_sse2(x: rdi, n: rsi, scale: rdx -> f32)
 */
.global bee_llm_softmax_sse2
bee_llm_softmax_sse2:
    movss xmm7, dword ptr [rdx]
    shufps xmm7, xmm7, 0
    movups xmm6, xmmword ptr [rdi]
    mov eax, 4
.Lsm_max:
    cmp rax, rsi
    jae .Lsm_max_done
    movups xmm1, xmmword ptr [rdi + rax * 4]
    maxps xmm6, xmm1
    add rax, 4
    jmp .Lsm_max
.Lsm_max_done:
    movaps xmm1, xmm6
    movhlps xmm1, xmm6
    maxps xmm6, xmm1
    movaps xmm1, xmm6
    shufps xmm1, xmm1, 0x55
    maxss xmm6, xmm1
    shufps xmm6, xmm6, 0
    xorps xmm5, xmm5
    xor eax, eax
.Lsm_exp:
    movups xmm0, xmmword ptr [rdi + rax * 4]
    subps xmm0, xmm6
    mulps xmm0, xmm7
    BEE_EXP
    movups xmmword ptr [rdi + rax * 4], xmm0
    addps xmm5, xmm0
    add rax, 4
    cmp rax, rsi
    jb .Lsm_exp
    movaps xmm0, xmm5
    BEE_HSUM
    movss xmm1, dword ptr [rip + bee_llm_one]
    divss xmm1, xmm0
    shufps xmm1, xmm1, 0
    xor eax, eax
.Lsm_norm:
    movups xmm0, xmmword ptr [rdi + rax * 4]
    mulps xmm0, xmm1
    movups xmmword ptr [rdi + rax * 4], xmm0
    add rax, 4
    cmp rax, rsi
    jb .Lsm_norm
    ret

/*
 * y[i] = x[i] / sqrt(mean(x^2) + eps) * w[i]     (n > 0, a multiple of 4; y may be x)
 * bee_llm_rmsnorm_sse2(y: rdi, x: rsi, w: rdx, n: rcx, eps: r8 -> f32)
 */
.global bee_llm_rmsnorm_sse2
bee_llm_rmsnorm_sse2:
    xorps xmm0, xmm0
    xor eax, eax
.Lrn_sum:
    movups xmm1, xmmword ptr [rsi + rax * 4]
    mulps xmm1, xmm1
    addps xmm0, xmm1
    add rax, 4
    cmp rax, rcx
    jb .Lrn_sum
    BEE_HSUM
    cvtsi2ss xmm1, rcx
    divss xmm0, xmm1
    addss xmm0, dword ptr [r8]
    sqrtss xmm0, xmm0
    movss xmm1, dword ptr [rip + bee_llm_one]
    divss xmm1, xmm0
    shufps xmm1, xmm1, 0
    xor eax, eax
.Lrn_apply:
    movups xmm0, xmmword ptr [rsi + rax * 4]
    mulps xmm0, xmm1
    movups xmm2, xmmword ptr [rdx + rax * 4]
    mulps xmm0, xmm2
    movups xmmword ptr [rdi + rax * 4], xmm0
    add rax, 4
    cmp rax, rcx
    jb .Lrn_apply
    ret

/*
 * y[i] += x[i]     (n > 0, a multiple of 4)
 * bee_llm_add_sse2(y: rdi, x: rsi, n: rdx)
 */
.global bee_llm_add_sse2
bee_llm_add_sse2:
    xor eax, eax
.Ladd_loop:
    movups xmm0, xmmword ptr [rdi + rax * 4]
    movups xmm1, xmmword ptr [rsi + rax * 4]
    addps xmm0, xmm1
    movups xmmword ptr [rdi + rax * 4], xmm0
    add rax, 4
    cmp rax, rdx
    jb .Ladd_loop
    ret

/*
 * y[i] = g[i] / (1 + e^-g[i]) * u[i]     (SiLU(g) * u; n > 0, a multiple of 4)
 * bee_llm_silu_mul_sse2(y: rdi, g: rsi, u: rdx, n: rcx)
 */
.global bee_llm_silu_mul_sse2
bee_llm_silu_mul_sse2:
    xor eax, eax
.Lsilu_loop:
    movups xmm5, xmmword ptr [rsi + rax * 4]
    xorps xmm0, xmm0
    subps xmm0, xmm5
    BEE_EXP
    addps xmm0, xmmword ptr [rip + bee_llm_one]
    movups xmm1, xmmword ptr [rdx + rax * 4]
    mulps xmm1, xmm5
    divps xmm1, xmm0
    movups xmmword ptr [rdi + rax * 4], xmm1
    add rax, 4
    cmp rax, rcx
    jb .Lsilu_loop
    ret

/*
 * Rotate the pairs (x[2i], x[2i+1]) by the angles of one position:
 * x = x * c + swap(x) * s, with c = (cos, cos) and s = (-sin, sin) per pair.
 * bee_llm_rope_sse2(x: rdi, c: rsi, s: rdx, n: rcx)     (n > 0, a multiple of 4)
 */
.global bee_llm_rope_sse2
bee_llm_rope_sse2:
    xor eax, eax
.Lrope_loop:
    movups xmm0, xmmword ptr [rdi + rax * 4]
    movaps xmm1, xmm0
    shufps xmm1, xmm1, 0xB1
    movups xmm2, xmmword ptr [rsi + rax * 4]
    mulps xmm0, xmm2
    movups xmm2, xmmword ptr [rdx + rax * 4]
    mulps xmm1, xmm2
    addps xmm0, xmm1
    movups xmmword ptr [rdi + rax * 4], xmm0
    add rax, 4
    cmp rax, rcx
    jb .Lrope_loop
    ret
