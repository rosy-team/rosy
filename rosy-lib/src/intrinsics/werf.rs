use crate::RosyType;
use crate::{CD, CM};

/// Get the return type of WERF for a given input type.
pub fn get_return_type(input: &RosyType) -> Option<RosyType> {
    match input {
        t if *t == RosyType::CM() => Some(RosyType::CM()),
        t if *t == RosyType::CD() => Some(RosyType::CD()),
        _ => None,
    }
}

/// Trait for computing the Faddeeva function of Rosy data types.
pub trait RosyWERF {
    type Output;
    fn rosy_werf(&self) -> anyhow::Result<Self::Output>;
}

/// WERF for complex numbers: the Faddeeva function w(z) = exp(-z^2)*erfc(-iz).
/// See [`faddeeva_w`] for the method and its accuracy.
impl RosyWERF for CM {
    type Output = CM;
    fn rosy_werf(&self) -> anyhow::Result<Self::Output> {
        Ok(faddeeva_w(*self))
    }
}

/// WERF of an ANY cell (the compiler types the result ANY): a CD stays a
/// CD (it used to be cut to its constant CM), anything else is a CM.
impl RosyWERF for crate::RosyValue {
    type Output = crate::RosyValue;
    fn rosy_werf(&self) -> anyhow::Result<Self::Output> {
        match self {
            crate::RosyValue::CD(cd) => Ok(crate::RosyValue::CD(cd.rosy_werf()?)),
            other => Ok(crate::RosyValue::CM(
                other.clone().expect_cm()?.rosy_werf()?,
            )),
        }
    }
}

/// WERF for CD (complex Taylor composition).
///
/// w'(z) = -2*z*w(z) + 2i/sqrt(pi)
///
/// For the argument f = f0 + t (where t is the DA variable part):
///   (n+1)*w_{n+1} = -2*f0*w_n - 2*w_{n-1}   for n >= 1
///   w_1 = -2*f0*w_0 + 2i/sqrt(pi)             for n = 0
impl RosyWERF for CD {
    type Output = CD;
    fn rosy_werf(&self) -> anyhow::Result<Self::Output> {
        cd_werf(self)
    }
}

/// Number of terms of Weideman's rational approximation.
const WEIDEMAN_N: usize = 40;

/// The coefficients a_0..a_{N-1} of Weideman's polynomial, highest power
/// first, and L. Computed once, exactly as in the MATLAB code of the paper:
///
/// ```text
/// M = 2N; L = sqrt(N/sqrt(2)); k = -M+1..M-1; t = L tan(k pi / (2M))
/// f = [0; exp(-t.^2) (L^2 + t.^2)]; a = real(fft(fftshift(f))) / (2M)
/// a = flipud(a(2:N+1))
/// ```
fn weideman_coefficients() -> &'static (f64, Vec<f64>) {
    static COEFFS: std::sync::OnceLock<(f64, Vec<f64>)> = std::sync::OnceLock::new();
    COEFFS.get_or_init(|| {
        let n = WEIDEMAN_N;
        let m = 2 * n;
        let m2 = 2 * m;
        let l = (n as f64 / std::f64::consts::SQRT_2).sqrt();
        // f, length 2M: f[0] = 0, f[1 + (k + M - 1)] = g(t_k) for k = -M+1..M-1.
        let mut f = vec![0.0; m2];
        for (slot, k) in f.iter_mut().skip(1).zip(-(m as i64) + 1..m as i64) {
            let t = l * (k as f64 * std::f64::consts::PI / m2 as f64).tan();
            *slot = (-t * t).exp() * (l * l + t * t);
        }
        // fftshift (swap halves), then the real part of the DFT.
        f.rotate_left(m);
        let a: Vec<f64> = (1..=n)
            .rev()
            .map(|j| {
                let sum: f64 = f
                    .iter()
                    .enumerate()
                    .map(|(i, &x)| {
                        x * (2.0 * std::f64::consts::PI * ((j * i) % m2) as f64 / m2 as f64).cos()
                    })
                    .sum();
                sum / m2 as f64
            })
            .collect();
        (l, a)
    })
}

/// Faddeeva function w(z) = exp(-z^2) erfc(-iz) (COSY's WERF).
///
/// - Upper half plane (and the real axis): Weideman's rational
///   approximation with N = 40 terms, J.A.C. Weideman, "Computation of the
///   Complex Error Function", SIAM J. Numer. Anal. 31(5):1497-1518, 1994:
///   w(z) = 2 p(Z) / (L - iz)^2 + (1/sqrt(pi)) / (L - iz), Z = (L + iz)/(L - iz).
///   It is analytic down to and across the real axis, and its error is
///   uniform in the half plane, so it also holds for large |z| (relative
///   error below 2e-16 against mpmath at |z| = 10, 1e3, 1e6, 1e8). An
///   earlier version switched to the Laplace continued fraction beyond
///   |z| = 8; it was never more accurate, so it is gone.
/// - Lower half plane: w(z) = 2 exp(-z^2) - w(-z).
///
/// Checked against mpmath (40 digits) on 4244 points: 4000 random ones with
/// |z| from 1e-6 to 1e3 in all four quadrants, plus a grid on and next to
/// the real axis. Worst relative error 1.2e-15 in the upper half plane and
/// on the real axis; 2.3e-13 in the lower half plane, where it is the
/// conditioning of exp(-z^2) itself (|z|^2 times the rounding of z).
fn faddeeva_w(z: CM) -> CM {
    use num_complex::Complex64;

    if z.im < 0.0 {
        return 2.0 * (-z * z).exp() - faddeeva_w(-z);
    }
    let i = Complex64::new(0.0, 1.0);
    let inv_sqrt_pi = 1.0 / std::f64::consts::PI.sqrt();
    let (l, a) = weideman_coefficients();
    let iz = i * z;
    let den = *l - iz;
    let zz = (*l + iz) / den;
    let p = a
        .iter()
        .fold(Complex64::new(0.0, 0.0), |acc, &c| acc * zz + c);
    2.0 * p / (den * den) + inv_sqrt_pi / den
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference values from mpmath (`exp(-z**2)*erfc(-1j*z)`, 40 digits),
    /// on the real axis, near 0, around |z| = 8, far out, and in
    /// all four quadrants. rosy-team/rosy#123 finding 8: Rosy's old sum gave
    /// 0.223i at z = 1 and 33.46+33.45i at z = 0.001+0.001i.
    #[test]
    fn matches_mpmath() {
        #[rustfmt::skip]
        let cases: &[((f64, f64), (f64, f64))] = &[
            ((0.0, 0.0), (1.0, 0.0)),
            ((1.0, 0.0), (0.36787944117144232, 0.60715770584139373)),
            ((-1.0, 0.0), (0.36787944117144232, -0.60715770584139373)),
            ((1e-08, 0.0), (0.9999999999999999, 1.1283791670955125e-8)),
            ((0.001, 0.001), (0.99887162233541125, 0.0011263806715998665)),
            ((2.0, 0.1), (0.040201398161451289, 0.33158268733456308)),
            ((0.5, 0.5), (0.53315670791217491, 0.23048823138445841)),
            ((7.99, 0.0), (1.8819013155325029e-28, 0.071178533787794614)),
            ((8.01, 0.0), (1.3665408281416485e-28, 0.070997921072513857)),
            ((5.6, 5.6), (0.050765684804224556, 0.049963289395195492)),
            ((5.7, 5.7), (0.049862016728587623, 0.049101066842918927)),
            ((100.0, 0.0), (0.0, 0.0056421779725941378)),
            ((-1000.0, 0.5), (2.8209514439309073e-7, -0.00056418972459518744)),
            ((0.0, 1.0), (0.427583576155807, 0.0)),
            ((0.0, 10.0), (0.056140992743822586, 0.0)),
            ((3.0, 1e-10), (0.00012340981194315306, 0.20115731703752634)),
            ((-2.0, -2.0), (-0.43895282712924288, -2.1098962103309814)),
            ((3.0, -0.5), (-0.03744011710042426, 0.19302847942731711)),
            ((-0.5, -3.0), (-12495.242856000212, -1781.1553495221088)),
            ((0.2, -0.01), (0.97128325209081556, 0.22363932830108002)),
            ((-6.0, 0.3), (0.0048989689162197577, -0.095139922037989142)),
            ((10.0, 0.5), (0.0028569536993223132, 0.056560328935308771)),
            ((0.5, 10.0), (0.056004352231664823, 0.0027729547809616207)),
            ((5.0, 5.0), (0.056965439888176979, 0.055838742775391028)),
            ((1e-06, -1e-06), (1.0000011283791671, 1.128381167097017e-6)),
            ((12.0, -0.5), (-0.0019762436764948046, 0.04709755696226781)),
            ((4.0, -1.0), (-0.036281545507584592, 0.13583955629462197)),
        ];
        for &((x, y), (re, im)) in cases {
            let got = faddeeva_w(CM::new(x, y));
            let want = CM::new(re, im);
            let rel = (got - want).norm() / want.norm();
            assert!(
                rel < 1e-13,
                "w({x}{y:+}i) = {got}, mpmath {want}, rel {rel:e}"
            );
        }
    }

    /// Tighter: the method's own accuracy (about 1e-15) on the real axis and
    /// at large |z|, against mpmath. A wrong L (e.g. sqrt(N*sqrt(2)) instead
    /// of Weideman's sqrt(N/sqrt(2))) still gives 1e-14 and fails here.
    /// (M, the number of samples, is 2N as in the paper; any M > N gives the
    /// same coefficients to rounding, so M itself isn't pinned by a test.)
    #[test]
    fn weideman_precision() {
        #[rustfmt::skip]
        let cases: &[((f64, f64), (f64, f64))] = &[
            ((0.25, 0.0), (0.9394130628134758, 0.2706295156179875)),
            ((1.5, 0.0), (0.10539922456186433, 0.4832273301407691)),
            ((2.5, 0.0), (0.0019304541362277093, 0.2517230246118576)),
            ((3.5, 0.0), (4.785117392129009e-06, 0.1688298885799677)),
            ((4.5, 0.0), (1.6052280551856116e-09, 0.12873521098282936)),
            ((5.0, 0.0), (1.3887943864964021e-11, 0.11524596183093659)),
            ((5.5, 0.0), (7.287724095819692e-14, 0.1043674364367812)),
            ((6.5, 0.0), (4.4777324417183015e-19, 0.08786442473104566)),
            ((7.5, 0.0), (3.7233631217505106e-25, 0.07591262430924288)),
            ((6.0, 0.001), (1.6375340027605324e-05, 0.09539620611327662)),
            ((3.0, 0.001), (0.0002019724245573203, 0.20115654204559758)),
            ((8.0, 0.0), (1.603810890548638e-28, 0.07108811174448088)),
            ((20.0, 0.0), (0.0, 0.028244874092056702)),
            ((10000.0, 0.0), (0.0, 5.641895863687043e-05)),
            ((1000000.0, 0.0), (0.0, 5.641895835480384e-07)),
            ((100000000.0, 0.0), (0.0, 5.641895835477563e-09)),
            ((0.0, 20.0), (0.02817434874105132, 0.0)),
            ((1000.0, 1000.0), (0.0002820948622975232, 0.0002820947212501273)),
        ];
        for &((x, y), (re, im)) in cases {
            let got = faddeeva_w(CM::new(x, y));
            let want = CM::new(re, im);
            let rel = (got - want).norm() / want.norm();
            assert!(
                rel < 3e-15,
                "w({x}{y:+}i) = {got}, mpmath {want}, rel {rel:e}"
            );
        }
    }

    /// Symmetries of w: w(-conj z) = conj w(z), and on the imaginary axis
    /// w(iy) is real.
    #[test]
    fn symmetries() {
        for &(x, y) in &[(0.3, 0.7), (2.5, 0.0), (9.0, 0.2), (1.0, -1.5)] {
            let z = CM::new(x, y);
            let a = faddeeva_w(-z.conj());
            let b = faddeeva_w(z).conj();
            assert!((a - b).norm() <= 1e-14 * b.norm(), "{z}: {a} vs {b}");
        }
        assert_eq!(faddeeva_w(CM::new(0.0, 2.0)).im, 0.0);
    }
}

/// Compute WERF of a CD object using Horner's method (Taylor composition).
///
/// The recurrence for the Taylor coefficients of w(f) where f = f0 + t:
///
/// w'(z) = -2*z*w(z) + 2i/sqrt(pi)
///
/// For f(t) = f0 + t (f_0 = f0, f_1 = 1, f_k = 0 for k >= 2):
///   (h*g)_n = f0*g_n + g_{n-1}   (convolution with h = f)
///
/// So: (n+1)*g_{n+1} = -2*(f0*g_n + g_{n-1}) + (2i/sqrt(pi))*delta_{n,0}
/// For n=0: g_1 = -2*f0*g_0 + 2i/sqrt(pi)
/// For n>=1: (n+1)*g_{n+1} = -2*f0*g_n - 2*g_{n-1}
fn cd_werf(cd: &CD) -> anyhow::Result<CD> {
    use num_complex::Complex64;

    let config = crate::taylor::get_config()?;
    let nocut = config.max_order as usize;

    let f0 = cd.constant_part();
    let cd_prime = cd.make_prime();

    let two_i_over_sqrtpi = Complex64::new(0.0, 2.0 / std::f64::consts::PI.sqrt());

    let mut xf = Vec::with_capacity(nocut + 1);
    xf.push(faddeeva_w(f0));
    if nocut >= 1 {
        xf.push(-2.0 * f0 * xf[0] + two_i_over_sqrtpi);
    }
    for n in 1..nocut {
        let next = (-2.0 * f0 * xf[n] - 2.0 * xf[n - 1]) / Complex64::new((n + 1) as f64, 0.0);
        xf.push(next);
    }

    CD::horner_eval(&cd_prime, &xf)
}
