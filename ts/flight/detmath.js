// Math that gives the same bits on every machine. The flight is counted by the server and repeated by every client
// (shared/mirror.js): to stay together for good, both must get the same double from the same double. Adding,
// multiplying, dividing and Math.sqrt are exact by IEEE 754 in every JS engine; Math.exp, Math.hypot, Math.log and the
// trigonometry are not — each engine has its own (V8 and SpiderMonkey take fdlibm, JavaScriptCore the system's libm).
// So the flight uses these instead.

const DV = new DataView(new ArrayBuffer(8));
const hiOf = x => { DV.setFloat64(0, x); return DV.getUint32(0); };

// e^x — fdlibm's __ieee754_exp (Sun, 1993), line by line: reduce to x = k·ln2 + r, |r| ≤ ln2/2, take e^r from a
// rational fit and put k into the exponent's bits. Under 1 ulp from the truth, and bit for bit what V8 gives on 4
// million arguments but one (e^1: V8 answers Math.E, fdlibm the double next to it).
const LN2_HI = 6.93147180369123816490e-01, LN2_LO = 1.90821492927058770002e-10, INV_LN2 = 1.44269504088896338700e+00;
const P1 = 1.66666666666666019037e-01, P2 = -2.77777777770155933842e-03, P3 = 6.61375632143793436117e-05,
  P4 = -1.65339022054652515390e-06, P5 = 4.13813679705723846039e-08;
const O_THRESHOLD = 7.09782712893383973096e+02, U_THRESHOLD = -7.45133219101941108420e+02;
const TWOM1000 = 9.33263618503218878990e-302;
export function exp(x) {
  let hx = hiOf(x);
  const xsb = hx >>> 31;
  hx &= 0x7fffffff;
  if (hx >= 0x40862E42) {                       // |x| ≥ 709.78…: overflow, underflow, ±∞, NaN
    if (hx >= 0x7ff00000) return Number.isNaN(x) ? x : xsb === 0 ? x : 0;
    if (x > O_THRESHOLD) return Infinity;
    if (x < U_THRESHOLD) return 0;
  }
  let hi = 0, lo = 0, k = 0;
  if (hx > 0x3fd62e42) {                        // |x| > ln2/2
    if (hx < 0x3FF0A2B2) {                      // and < 1.5·ln2
      hi = xsb ? x + LN2_HI : x - LN2_HI; lo = xsb ? -LN2_LO : LN2_LO; k = xsb ? -1 : 1;
    } else {
      k = Math.trunc(INV_LN2 * x + (xsb ? -0.5 : 0.5));
      hi = x - k * LN2_HI;                      // (exact)
      lo = k * LN2_LO;
    }
    x = hi - lo;
  } else if (hx < 0x3e300000) {                 // |x| < 2^-28
    return 1 + x;
  }
  const t = x * x, c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
  if (k === 0) return 1 - ((x * c) / (c - 2) - x);
  let y = 1 - ((lo - (x * c) / (2 - c)) - hi);
  // y·2^k: k into the exponent's bits (below 2^-1021 by way of 2^-1000, as fdlibm does)
  const small = k < -1021;
  DV.setFloat64(0, y);
  DV.setUint32(0, (DV.getUint32(0) + ((small ? k + 1000 : k) << 20)) >>> 0);
  y = DV.getFloat64(0);
  return small ? y * TWOM1000 : y;
}

// the length of [x, y, z]: Math.hypot's answer may differ between engines in the last bit, this one may not (no
// overflow to fear: the farthest thing in a system is ~1e13 m, its square ~1e26)
export const hypot3 = (x, y, z) => Math.sqrt(x * x + y * y + z * z);
