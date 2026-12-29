//! The vector instructions that the loops by hand are written with. They have the names of x86-64, and there they are just that. On ARM64
//! each is what NEON has for it, one or two instructions for most, and 32 bytes are two registers. The results are the same bit for bit.
//! One difference: where a number does not fit into an integer (`cvttps`), it becomes the nearest one that does. Nobody lets it get that far.
#[cfg(target_arch = "x86_64")]
pub use std::arch::x86_64::*;
#[cfg(target_arch = "aarch64")]
pub use neon::*;

#[cfg(target_arch = "aarch64")]
#[allow(non_camel_case_types)]
mod neon {
    use std::arch::aarch64::*;
    use std::mem::transmute as t;

    pub type __m128i = uint8x16_t;
    pub type __m128 = float32x4_t;
    pub type __m128d = float64x2_t;
    #[derive(Clone, Copy)] #[repr(C)] pub struct __m256i(__m128i, __m128i);
    #[derive(Clone, Copy)] #[repr(C)] pub struct __m256(__m128, __m128);
    pub const _CMP_EQ_OQ: i32 = 0;
    pub const _CMP_GT_OQ: i32 = 30;
    pub const _MM_HINT_T0: i32 = 3;

    /// `name(a, b) as lanes: what NEON does with them`; the second name is the same for 32 bytes
    macro_rules! two { ($($n:ident $($w:ident)?: $f:ident($l:ty);)*) => { $(
        #[inline(always)] pub unsafe fn $n(a: __m128i, b: __m128i) -> __m128i { t($f(t::<_, $l>(a), t::<_, $l>(b))) }
        $(#[inline(always)] pub unsafe fn $w(a: __m256i, b: __m256i) -> __m256i { __m256i($n(a.0, b.0), $n(a.1, b.1)) })?
    )* } }
    two! {
        _mm_add_epi8 _mm256_add_epi8: vaddq_u8(uint8x16_t); _mm_add_epi16 _mm256_add_epi16: vaddq_u16(uint16x8_t); _mm_add_epi32 _mm256_add_epi32: vaddq_u32(uint32x4_t); _mm_add_epi64: vaddq_u64(uint64x2_t);
        _mm_sub_epi8: vsubq_u8(uint8x16_t); _mm_sub_epi16 _mm256_sub_epi16: vsubq_u16(uint16x8_t); _mm_sub_epi32 _mm256_sub_epi32: vsubq_u32(uint32x4_t);
        _mm_adds_epi8: vqaddq_s8(int8x16_t); _mm_adds_epi16: vqaddq_s16(int16x8_t); _mm_adds_epu8: vqaddq_u8(uint8x16_t); _mm_adds_epu16: vqaddq_u16(uint16x8_t);
        _mm_subs_epi8: vqsubq_s8(int8x16_t); _mm_subs_epu8: vqsubq_u8(uint8x16_t); _mm_subs_epu16: vqsubq_u16(uint16x8_t);
        _mm_and_si128 _mm256_and_si256: vandq_u8(uint8x16_t); _mm_or_si128 _mm256_or_si256: vorrq_u8(uint8x16_t); _mm_xor_si128 _mm256_xor_si256: veorq_u8(uint8x16_t);
        _mm_avg_epu8: vrhaddq_u8(uint8x16_t); _mm_mullo_epi16 _mm256_mullo_epi16: vmulq_u16(uint16x8_t); _mm_mullo_epi32 _mm256_mullo_epi32: vmulq_u32(uint32x4_t);
        _mm_max_epi16 _mm256_max_epi16: vmaxq_s16(int16x8_t); _mm_max_epi32 _mm256_max_epi32: vmaxq_s32(int32x4_t); _mm_max_epu8: vmaxq_u8(uint8x16_t);
        _mm_min_epi16 _mm256_min_epi16: vminq_s16(int16x8_t); _mm_min_epi32 _mm256_min_epi32: vminq_s32(int32x4_t); _mm_min_epu8: vminq_u8(uint8x16_t);
        _mm_cmpeq_epi8: vceqq_u8(uint8x16_t); _mm_cmpeq_epi16: vceqq_u16(uint16x8_t); _mm_cmpeq_epi32 _mm256_cmpeq_epi32: vceqq_u32(uint32x4_t);
        _mm_cmpgt_epi8: vcgtq_s8(int8x16_t); _mm_cmpgt_epi32 _mm256_cmpgt_epi32: vcgtq_s32(int32x4_t);
        _mm_unpacklo_epi8 _mm256_unpacklo_epi8: vzip1q_u8(uint8x16_t); _mm_unpackhi_epi8 _mm256_unpackhi_epi8: vzip2q_u8(uint8x16_t);
        _mm_unpacklo_epi16 _mm256_unpacklo_epi16: vzip1q_u16(uint16x8_t); _mm_unpackhi_epi16 _mm256_unpackhi_epi16: vzip2q_u16(uint16x8_t);
        _mm_unpacklo_epi32 _mm256_unpacklo_epi32: vzip1q_u32(uint32x4_t); _mm_unpackhi_epi32 _mm256_unpackhi_epi32: vzip2q_u32(uint32x4_t);
        _mm_unpacklo_epi64: vzip1q_u64(uint64x2_t); _mm_unpackhi_epi64: vzip2q_u64(uint64x2_t);
    }
    /// The same for what takes more than one instruction
    macro_rules! more { ($($n:ident $($w:ident)?: |$a:ident, $b:ident| $e:expr;)*) => { $(
        #[inline(always)] pub unsafe fn $n($a: __m128i, $b: __m128i) -> __m128i { t($e) }
        $(#[inline(always)] pub unsafe fn $w(a: __m256i, b: __m256i) -> __m256i { __m256i($n(a.0, b.0), $n(a.1, b.1)) })?
    )* } }
    more! {
        // not a, and b
        _mm_andnot_si128 _mm256_andnot_si256: |a, b| vbicq_u8(b, a);
        _mm_mulhi_epi16 _mm256_mulhi_epi16: |a, b| { let (x, y): (int16x8_t, int16x8_t) = (t(a), t(b)); vuzp2q_s16(t(vmull_s16(vget_low_s16(x), vget_low_s16(y))), t(vmull_high_s16(x, y))) };
        _mm_mulhi_epu16 _mm256_mulhi_epu16: |a, b| { let (x, y): (uint16x8_t, uint16x8_t) = (t(a), t(b)); vuzp2q_u16(t(vmull_u16(vget_low_u16(x), vget_low_u16(y))), t(vmull_high_u16(x, y))) };
        _mm_madd_epi16 _mm256_madd_epi16: |a, b| { let (x, y): (int16x8_t, int16x8_t) = (t(a), t(b)); vpaddq_s32(vmull_s16(vget_low_s16(x), vget_low_s16(y)), vmull_high_s16(x, y)) };
        // the first one has no signs, the second one has
        _mm_maddubs_epi16: |a, b| { let y: int8x16_t = t(b); let (l, h): (int16x8_t, int16x8_t) = (vmulq_s16(t(vmovl_u8(vget_low_u8(a))), vmovl_s8(vget_low_s8(y))), vmulq_s16(t(vmovl_high_u8(a)), vmovl_high_s8(y))); vqaddq_s16(vuzp1q_s16(l, h), vuzp2q_s16(l, h)) };
        _mm_packs_epi16: |a, b| vqmovn_high_s16(vqmovn_s16(t(a)), t(b));
        _mm_packs_epi32: |a, b| vqmovn_high_s32(vqmovn_s32(t(a)), t(b));
        _mm_packus_epi16 _mm256_packus_epi16: |a, b| vqmovun_high_s16(vqmovun_s16(t(a)), t(b));
        _mm_packus_epi32: |a, b| vqmovun_high_s32(vqmovun_s32(t(a)), t(b));
        _mm_sad_epu8: |a, b| vpaddlq_u32(vpaddlq_u16(vpaddlq_u8(vabdq_u8(a, b))));
        _mm_shuffle_epi8 _mm256_shuffle_epi8: |a, i| vqtbl1q_u8(a, vandq_u8(i, vdupq_n_u8(0x8f)));
    }
    /// Shifts by a constant
    macro_rules! by { ($($n:ident $w:ident: |$a:ident, $k:ident| $e:expr;)*) => { $(
        #[inline(always)] pub unsafe fn $n<const N: i32>($a: __m128i) -> __m128i { let $k = N; t($e) }
        #[inline(always)] pub unsafe fn $w<const N: i32>(a: __m256i) -> __m256i { __m256i($n::<N>(a.0), $n::<N>(a.1)) }
    )* } }
    by! {
        _mm_slli_epi16 _mm256_slli_epi16: |a, n| vshlq_u16(t(a), vdupq_n_s16(n as i16));
        _mm_slli_epi32 _mm256_slli_epi32: |a, n| vshlq_u32(t(a), vdupq_n_s32(n));
        _mm_slli_epi64 _mm256_slli_epi64: |a, n| vshlq_u64(t(a), vdupq_n_s64(n as i64));
        _mm_srli_epi16 _mm256_srli_epi16: |a, n| vshlq_u16(t(a), vdupq_n_s16(-n as i16));
        _mm_srli_epi32 _mm256_srli_epi32: |a, n| vshlq_u32(t(a), vdupq_n_s32(-n));
        _mm_srli_epi64 _mm256_srli_epi64: |a, n| vshlq_u64(t(a), vdupq_n_s64(-n as i64));
        _mm_srai_epi16 _mm256_srai_epi16: |a, n| vshlq_s16(t(a), vdupq_n_s16(-n as i16));
        _mm_srai_epi32 _mm256_srai_epi32: |a, n| vshlq_s32(t(a), vdupq_n_s32(-n));
        _mm_shufflelo_epi16 _mm256_shufflelo_epi16: |a, n| { let v: [u16; 8] = t(a); let k = |i: i32| v[(n >> 2 * i & 3) as usize]; [k(0), k(1), k(2), k(3), v[4], v[5], v[6], v[7]] };
        _mm_shufflehi_epi16 _mm256_shufflehi_epi16: |a, n| { let v: [u16; 8] = t(a); let k = |i: i32| v[4 + (n >> 2 * i & 3) as usize]; [v[0], v[1], v[2], v[3], k(0), k(1), k(2), k(3)] };
        _mm_shuffle_epi32 _mm256_shuffle_epi32: |a, n| { let v: [u32; 4] = t(a); let k = |i: i32| v[(n >> 2 * i & 3) as usize]; [k(0), k(1), k(2), k(3)] };
        _mm_slli_si128 _mm256_slli_si256: |a, n| { let z = vdupq_n_u8(0); match n { 0 => a, 1 => vextq_u8::<15>(z, a), 2 => vextq_u8::<14>(z, a), 4 => vextq_u8::<12>(z, a), 8 => vextq_u8::<8>(z, a), 12 => vextq_u8::<4>(z, a), _ => unreachable!() } };
        _mm_srli_si128 _mm256_srli_si256: |a, n| { let z = vdupq_n_u8(0); match n { 0 => a, 1 => vextq_u8::<1>(a, z), 2 => vextq_u8::<2>(a, z), 4 => vextq_u8::<4>(a, z), 8 => vextq_u8::<8>(a, z), 12 => vextq_u8::<12>(a, z), _ => unreachable!() } };
    }
    /// Shifts by what is in a register: more than there are bits leaves nothing, or the sign
    #[inline(always)] unsafe fn times(n: __m128i) -> int32x4_t { vdupq_n_s32(-(vgetq_lane_u64::<0>(t(n)).min(32) as i32)) }
    #[inline(always)] pub unsafe fn _mm_sra_epi32(a: __m128i, n: __m128i) -> __m128i { t(vshlq_s32(t(a), times(n))) }
    #[inline(always)] pub unsafe fn _mm256_srl_epi32(a: __m256i, n: __m128i) -> __m256i { let k = times(n); __m256i(t(vshlq_u32(t(a.0), k)), t(vshlq_u32(t(a.1), k))) }
    #[inline(always)] pub unsafe fn _mm_alignr_epi8<const N: i32>(a: __m128i, b: __m128i) -> __m128i { vextq_u8::<N>(b, a) }

    // ---- in and out ----
    #[inline(always)] pub unsafe fn _mm_loadu_si128(p: *const __m128i) -> __m128i { vld1q_u8(p as *const u8) }
    #[inline(always)] pub unsafe fn _mm_storeu_si128(p: *mut __m128i, a: __m128i) { vst1q_u8(p as *mut u8, a) }
    #[inline(always)] pub unsafe fn _mm_loadl_epi64(p: *const __m128i) -> __m128i { vcombine_u8(vld1_u8(p as *const u8), vdup_n_u8(0)) }
    #[inline(always)] pub unsafe fn _mm_storel_epi64(p: *mut __m128i, a: __m128i) { vst1_u8(p as *mut u8, vget_low_u8(a)) }
    #[inline(always)] pub unsafe fn _mm_loadh_pd(a: __m128d, p: *const f64) -> __m128d { t(vcombine_u8(vget_low_u8(t(a)), vld1_u8(p as *const u8))) }
    #[inline(always)] pub unsafe fn _mm_castpd_si128(a: __m128d) -> __m128i { t(a) }
    #[inline(always)] pub unsafe fn _mm_castsi128_pd(a: __m128i) -> __m128d { t(a) }
    #[inline(always)] pub unsafe fn _mm256_loadu_si256(p: *const __m256i) -> __m256i { let p = p as *const u8; __m256i(vld1q_u8(p), vld1q_u8(p.add(16))) }
    #[inline(always)] pub unsafe fn _mm256_load_si256(p: *const __m256i) -> __m256i { _mm256_loadu_si256(p) }
    #[inline(always)] pub unsafe fn _mm256_storeu_si256(p: *mut __m256i, a: __m256i) { let p = p as *mut u8; vst1q_u8(p, a.0); vst1q_u8(p.add(16), a.1) }
    #[inline(always)] pub unsafe fn _mm256_store_si256(p: *mut __m256i, a: __m256i) { _mm256_storeu_si256(p, a) }
    #[inline(always)] pub unsafe fn _mm256_loadu_ps(p: *const f32) -> __m256 { __m256(vld1q_f32(p), vld1q_f32(p.add(4))) }
    #[inline(always)] pub unsafe fn _mm256_load_ps(p: *const f32) -> __m256 { _mm256_loadu_ps(p) }
    #[inline(always)] pub unsafe fn _mm256_storeu_ps(p: *mut f32, a: __m256) { vst1q_f32(p, a.0); vst1q_f32(p.add(4), a.1) }
    #[inline(always)] pub unsafe fn _mm256_store_ps(p: *mut f32, a: __m256) { _mm256_storeu_ps(p, a) }
    #[inline(always)] pub unsafe fn _mm_prefetch<const HINT: i32>(p: *const i8) { std::arch::asm!("prfm pldl1keep, [{}]", in(reg) p, options(nostack, preserves_flags, readonly)) }

    // ---- made of numbers ----
    #[inline(always)] pub unsafe fn _mm_setzero_si128() -> __m128i { vdupq_n_u8(0) }
    #[inline(always)] pub unsafe fn _mm_set1_epi8(v: i8) -> __m128i { t(vdupq_n_s8(v)) }
    #[inline(always)] pub unsafe fn _mm_set1_epi16(v: i16) -> __m128i { t(vdupq_n_s16(v)) }
    #[inline(always)] pub unsafe fn _mm_set1_epi32(v: i32) -> __m128i { t(vdupq_n_s32(v)) }
    #[inline(always)] pub unsafe fn _mm_set1_epi64x(v: i64) -> __m128i { t(vdupq_n_s64(v)) }
    #[inline(always)] pub unsafe fn _mm_set_epi32(d: i32, c: i32, b: i32, a: i32) -> __m128i { t([a, b, c, d]) }
    #[inline(always)] pub unsafe fn _mm_setr_epi8(a: i8, b: i8, c: i8, d: i8, e: i8, f: i8, g: i8, h: i8, i: i8, j: i8, k: i8, l: i8, m: i8, n: i8, o: i8, p: i8) -> __m128i { t([a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]) }
    #[inline(always)] pub unsafe fn _mm_cvtsi32_si128(v: i32) -> __m128i { t(vsetq_lane_s32::<0>(v, vdupq_n_s32(0))) }
    #[inline(always)] pub unsafe fn _mm_cvtsi64_si128(v: i64) -> __m128i { t(vsetq_lane_s64::<0>(v, vdupq_n_s64(0))) }
    #[inline(always)] pub unsafe fn _mm_cvtsi128_si32(a: __m128i) -> i32 { vgetq_lane_s32::<0>(t(a)) }
    #[inline(always)] pub unsafe fn _mm_cvtsi128_si64(a: __m128i) -> i64 { vgetq_lane_s64::<0>(t(a)) }
    #[inline(always)] pub unsafe fn _mm_extract_epi16<const N: i32>(a: __m128i) -> i32 { vgetq_lane_u16::<N>(t(a)) as i32 }
    #[inline(always)] pub unsafe fn _mm_extract_epi64<const N: i32>(a: __m128i) -> i64 { vgetq_lane_s64::<N>(t(a)) }
    #[inline(always)] pub unsafe fn _mm_setzero_ps() -> __m128 { vdupq_n_f32(0.) }
    #[inline(always)] pub unsafe fn _mm_set1_ps(v: f32) -> __m128 { vdupq_n_f32(v) }
    #[inline(always)] pub unsafe fn _mm_setr_ps(a: f32, b: f32, c: f32, d: f32) -> __m128 { t([a, b, c, d]) }
    #[inline(always)] pub unsafe fn _mm256_setzero_si256() -> __m256i { let v = _mm_setzero_si128(); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_set1_epi8(v: i8) -> __m256i { let v = _mm_set1_epi8(v); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_set1_epi16(v: i16) -> __m256i { let v = _mm_set1_epi16(v); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_set1_epi32(v: i32) -> __m256i { let v = _mm_set1_epi32(v); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_set1_epi64x(v: i64) -> __m256i { let v = _mm_set1_epi64x(v); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_setzero_ps() -> __m256 { _mm256_set1_ps(0.) }
    #[inline(always)] pub unsafe fn _mm256_set1_ps(v: f32) -> __m256 { let v = vdupq_n_f32(v); __m256(v, v) }
    #[inline(always)] pub unsafe fn _mm256_setr_epi32(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32) -> __m256i { __m256i(t([a, b, c, d]), t([e, f, g, h])) }
    #[inline(always)] pub unsafe fn _mm256_setr_epi8(a: i8, b: i8, c: i8, d: i8, e: i8, f: i8, g: i8, h: i8, i: i8, j: i8, k: i8, l: i8, m: i8, n: i8, o: i8, p: i8,
        aa: i8, bb: i8, cc: i8, dd: i8, ee: i8, ff: i8, gg: i8, hh: i8, ii: i8, jj: i8, kk: i8, ll: i8, mm: i8, nn: i8, oo: i8, pp: i8) -> __m256i {
        __m256i(t([a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]), t([aa, bb, cc, dd, ee, ff, gg, hh, ii, jj, kk, ll, mm, nn, oo, pp]))
    }
    #[inline(always)] pub unsafe fn _mm256_set_m128i(high: __m128i, low: __m128i) -> __m256i { __m256i(low, high) }
    #[inline(always)] pub unsafe fn _mm256_broadcastd_epi32(a: __m128i) -> __m256i { let v = t(vdupq_laneq_u32::<0>(t(a))); __m256i(v, v) }
    #[inline(always)] pub unsafe fn _mm256_broadcastsi128_si256(a: __m128i) -> __m256i { __m256i(a, a) }
    #[inline(always)] pub unsafe fn _mm256_castsi128_si256(a: __m128i) -> __m256i { __m256i(a, vdupq_n_u8(0)) }
    #[inline(always)] pub unsafe fn _mm256_castsi256_si128(a: __m256i) -> __m128i { a.0 }
    #[inline(always)] pub unsafe fn _mm256_extracti128_si256<const N: i32>(a: __m256i) -> __m128i { if N & 1 == 0 { a.0 } else { a.1 } }
    #[inline(always)] pub unsafe fn _mm256_inserti128_si256<const N: i32>(a: __m256i, b: __m128i) -> __m256i { if N & 1 == 0 { __m256i(b, a.1) } else { __m256i(a.0, b) } }
    #[inline(always)] pub unsafe fn _mm256_castps_si256(a: __m256) -> __m256i { t(a) }
    #[inline(always)] pub unsafe fn _mm256_castsi256_ps(a: __m256i) -> __m256 { t(a) }

    // ---- wider, and across ----
    #[inline(always)] pub unsafe fn _mm_cvtepu8_epi16(a: __m128i) -> __m128i { t(vmovl_u8(vget_low_u8(a))) }
    #[inline(always)] pub unsafe fn _mm256_cvtepu8_epi16(a: __m128i) -> __m256i { __m256i(t(vmovl_u8(vget_low_u8(a))), t(vmovl_high_u8(a))) }
    #[inline(always)] pub unsafe fn _mm256_cvtepi8_epi16(a: __m128i) -> __m256i { let v: int8x16_t = t(a); __m256i(t(vmovl_s8(vget_low_s8(v))), t(vmovl_high_s8(v))) }
    #[inline(always)] pub unsafe fn _mm256_cvtepu16_epi32(a: __m128i) -> __m256i { let v: uint16x8_t = t(a); __m256i(t(vmovl_u16(vget_low_u16(v))), t(vmovl_high_u16(v))) }
    #[inline(always)] pub unsafe fn _mm256_cvtepu8_epi32(a: __m128i) -> __m256i { _mm256_cvtepu16_epi32(t(vmovl_u8(vget_low_u8(a)))) }
    #[inline(always)] pub unsafe fn _mm256_permute2x128_si256<const N: i32>(a: __m256i, b: __m256i) -> __m256i {
        let half = |k: i32| if k & 8 != 0 { vdupq_n_u8(0) } else { match k & 3 { 0 => a.0, 1 => a.1, 2 => b.0, _ => b.1 } };
        __m256i(half(N), half(N >> 4))
    }
    #[inline(always)] pub unsafe fn _mm256_permutevar8x32_epi32(a: __m256i, i: __m256i) -> __m256i {
        let one = |i: __m128i| -> __m128i { let k = vmulq_n_u32(vandq_u32(t(i), vdupq_n_u32(7)), 0x0404_0404); vqtbl2q_u8(uint8x16x2_t(a.0, a.1), t(vaddq_u32(k, vdupq_n_u32(0x0302_0100)))) };
        __m256i(one(i.0), one(i.1))
    }
    #[inline(always)] unsafe fn signs(a: __m128i) -> uint8x16_t { const BIT: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128]; vandq_u8(vcltzq_s8(t(a)), t(BIT)) }
    #[inline(always)] pub unsafe fn _mm_movemask_epi8(a: __m128i) -> i32 { let v = signs(a); let v = vpaddq_u8(v, v); let v = vpaddq_u8(v, v); let v = vpaddq_u8(v, v); vgetq_lane_u16::<0>(t(v)) as i32 }
    #[inline(always)] pub unsafe fn _mm256_movemask_epi8(a: __m256i) -> i32 { let v = vpaddq_u8(signs(a.0), signs(a.1)); let v = vpaddq_u8(v, v); let v = vpaddq_u8(v, v); vgetq_lane_s32::<0>(t(v)) }
    #[inline(always)] pub unsafe fn _mm256_movemask_ps(a: __m256) -> i32 { const BIT: [u16; 8] = [1, 2, 4, 8, 16, 32, 64, 128]; let m: uint16x8_t = vuzp2q_u16(t(vcltzq_s32(t(a.0))), t(vcltzq_s32(t(a.1)))); vaddvq_u16(vandq_u16(m, t(BIT))) as i32 }
    #[inline(always)] unsafe fn none(a: __m128i) -> i32 { (vmaxvq_u32(t(a)) == 0) as i32 }
    #[inline(always)] pub unsafe fn _mm256_testz_si256(a: __m256i, b: __m256i) -> i32 { none(vorrq_u8(vandq_u8(a.0, b.0), vandq_u8(a.1, b.1))) }
    #[inline(always)] pub unsafe fn _mm256_testc_si256(a: __m256i, b: __m256i) -> i32 { none(vorrq_u8(vbicq_u8(b.0, a.0), vbicq_u8(b.1, a.1))) }
    #[inline(always)] pub unsafe fn _mm256_blendv_epi8(a: __m256i, b: __m256i, m: __m256i) -> __m256i { let one = |a, b, m: __m128i| vbslq_u8(vcltzq_s8(t(m)), b, a); __m256i(one(a.0, b.0, m.0), one(a.1, b.1, m.1)) }
    #[inline(always)] pub unsafe fn _mm256_blendv_ps(a: __m256, b: __m256, m: __m256) -> __m256 { let one = |a, b, m: __m128| vbslq_f32(vcltzq_s32(t(m)), b, a); __m256(one(a.0, b.0, m.0), one(a.1, b.1, m.1)) }
    #[inline(always)] pub unsafe fn _mm256_blend_epi16<const N: i32>(a: __m256i, b: __m256i) -> __m256i {
        let m: uint8x16_t = t([0, 1, 2, 3, 4, 5, 6, 7].map(|k| (N as u16 >> k & 1).wrapping_neg()));
        __m256i(vbslq_u8(m, b.0, a.0), vbslq_u8(m, b.1, a.1))
    }

    // ---- fractions ----
    macro_rules! fl { ($($n:ident $w:ident: |$a:ident, $b:ident| $e:expr;)*) => { $(
        #[inline(always)] pub unsafe fn $n($a: __m128, $b: __m128) -> __m128 { $e }
        #[inline(always)] pub unsafe fn $w(a: __m256, b: __m256) -> __m256 { __m256($n(a.0, b.0), $n(a.1, b.1)) }
    )* } }
    fl! {
        _mm_add_ps _mm256_add_ps: |a, b| vaddq_f32(a, b); _mm_sub_ps _mm256_sub_ps: |a, b| vsubq_f32(a, b); _mm_mul_ps _mm256_mul_ps: |a, b| vmulq_f32(a, b); _mm_div_ps _mm256_div_ps: |a, b| vdivq_f32(a, b);
        // what is no number, or the same, gives the second one
        _mm_min_ps _mm256_min_ps: |a, b| vbslq_f32(vcltq_f32(a, b), a, b); _mm_max_ps _mm256_max_ps: |a, b| vbslq_f32(vcgtq_f32(a, b), a, b);
    }
    #[inline(always)] pub unsafe fn _mm256_floor_ps(a: __m256) -> __m256 { __m256(vrndmq_f32(a.0), vrndmq_f32(a.1)) }
    #[inline(always)] pub unsafe fn _mm256_ceil_ps(a: __m256) -> __m256 { __m256(vrndpq_f32(a.0), vrndpq_f32(a.1)) }
    #[inline(always)] pub unsafe fn _mm256_moveldup_ps(a: __m256) -> __m256 { __m256(vtrn1q_f32(a.0, a.0), vtrn1q_f32(a.1, a.1)) }
    #[inline(always)] pub unsafe fn _mm256_movehdup_ps(a: __m256) -> __m256 { __m256(vtrn2q_f32(a.0, a.0), vtrn2q_f32(a.1, a.1)) }
    #[inline(always)] pub unsafe fn _mm256_shuffle_ps<const N: i32>(a: __m256, b: __m256) -> __m256 {
        let one = |a: __m128, b: __m128| -> __m128 { let (x, y): ([f32; 4], [f32; 4]) = (t(a), t(b)); let k = |i: i32| (N >> 2 * i & 3) as usize; t([x[k(0)], x[k(1)], y[k(2)], y[k(3)]]) };
        __m256(one(a.0, b.0), one(a.1, b.1))
    }
    #[inline(always)] pub unsafe fn _mm256_cmp_ps<const N: i32>(a: __m256, b: __m256) -> __m256 {
        let one = |a, b| -> __m128 { t(match N { _CMP_EQ_OQ => vceqq_f32(a, b), _CMP_GT_OQ => vcgtq_f32(a, b), _ => unreachable!() }) };
        __m256(one(a.0, b.0), one(a.1, b.1))
    }
    #[inline(always)] pub unsafe fn _mm_cvtepi32_ps(a: __m128i) -> __m128 { vcvtq_f32_s32(t(a)) }
    #[inline(always)] pub unsafe fn _mm_cvttps_epi32(a: __m128) -> __m128i { t(vcvtq_s32_f32(a)) }
    #[inline(always)] pub unsafe fn _mm256_cvtepi32_ps(a: __m256i) -> __m256 { __m256(vcvtq_f32_s32(t(a.0)), vcvtq_f32_s32(t(a.1))) }
    #[inline(always)] pub unsafe fn _mm256_cvttps_epi32(a: __m256) -> __m256i { __m256i(t(vcvtq_s32_f32(a.0)), t(vcvtq_s32_f32(a.1))) }
}
